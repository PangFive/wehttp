import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_map/flutter_map.dart';
import 'package:latlong2/latlong.dart';

import '../core.dart';
import '../main.dart';
import '../theme.dart';
import '../widgets.dart';

class LocationPage extends StatefulWidget {
  const LocationPage({super.key});

  @override
  State<LocationPage> createState() => _LocationPageState();
}

class _LocationPageState extends State<LocationPage>
    with WidgetsBindingObserver {
  final MapController _mapCtrl = MapController();
  final TextEditingController _searchCtrl = TextEditingController();

  bool _searching = false;
  bool _locating = false;
  bool _didInitialAltitudeSync = false;
  bool _showLayerPicker = false;
  List<_SearchResult> _results = const [];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (!_didInitialAltitudeSync) {
      _didInitialAltitudeSync = true;
      final core = CoreScope.of(context);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        if (core.mockAltitudeMode == 'auto' && core.autoElevation == null) {
          unawaited(core.fetchElevationForCurrentCoords());
        }
        if (core.apiLocOverrideAddress &&
            (core.apiLocCity.isEmpty || core.apiLocAddress.isEmpty)) {
          unawaited(core.fetchAddressForCurrentCoords());
        }
        if (core.hasLocationPermission && !core.mockLocRunning) {
          unawaited(core.refreshRealGpsAltitude(requestIfNeeded: false));
        }
      });
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _searchCtrl.dispose();
    _mapCtrl.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && mounted) {
      final core = CoreScope.of(context);
      core.refreshMockLocationStatus().then((_) {
        if (mounted && core.hasLocationPermission && !core.mockLocRunning) {
          unawaited(core.refreshRealGpsAltitude(requestIfNeeded: false));
        }
      });
    }
  }

  void _moveTo(Core core, double lat, double lng,
      {double? zoom, String? placeName}) {
    core.setMockCoords(lat, lng, placeName: placeName);
    final target = LatLng(lat.clamp(-90.0, 90.0), lng.clamp(-180.0, 180.0));
    try {
      _mapCtrl.move(target, zoom ?? _mapCtrl.camera.zoom);
    } catch (_) {}
  }

  (double, double)? _tryParseCoordsOrGoogleUrl(String raw) {
    final s = raw.trim();
    final atMatch = RegExp(r'@(-?\d+\.\d+),(-?\d+\.\d+)').firstMatch(s);
    if (atMatch != null) {
      final lat = double.tryParse(atMatch.group(1)!);
      final lng = double.tryParse(atMatch.group(2)!);
      if (lat != null && lng != null && lat.abs() <= 90 && lng.abs() <= 180) {
        return (lat, lng);
      }
    }
    final dMatch = RegExp(r'!3d(-?\d+\.\d+)!4d(-?\d+\.\d+)').firstMatch(s);
    if (dMatch != null) {
      final lat = double.tryParse(dMatch.group(1)!);
      final lng = double.tryParse(dMatch.group(2)!);
      if (lat != null && lng != null && lat.abs() <= 90 && lng.abs() <= 180) {
        return (lat, lng);
      }
    }
    final pairMatch =
        RegExp(r'(-?\d+(?:\.\d+)?)\s*[,;\s]\s*(-?\d+(?:\.\d+)?)').firstMatch(s);
    if (pairMatch != null &&
        !RegExp(r'[a-zA-Z]{3,}').hasMatch(s.replaceAll(RegExp(r'https?://\S+'), ''))) {
      final lat = double.tryParse(pairMatch.group(1)!);
      final lng = double.tryParse(pairMatch.group(2)!);
      if (lat != null && lng != null && lat.abs() <= 90 && lng.abs() <= 180) {
        return (lat, lng);
      }
    }
    return null;
  }

  Future<void> _runSearch(Core core) async {
    final q = _searchCtrl.text.trim();
    if (q.isEmpty) {
      setState(() => _results = const []);
      return;
    }
    final parsed = _tryParseCoordsOrGoogleUrl(q);
    if (parsed != null) {
      setState(() => _results = const []);
      FocusScope.of(context).unfocus();
      _moveTo(core, parsed.$1, parsed.$2, zoom: 17);
      return;
    }
    setState(() {
      _searching = true;
      _results = const [];
    });
    try {
      final uri = Uri.https('nominatim.openstreetmap.org', '/search', {
        'format': 'json',
        'limit': '5',
        'q': q,
      });
      final client = HttpClient()..connectionTimeout = const Duration(seconds: 8);
      try {
        final req = await client.getUrl(uri);
        req.headers.set(HttpHeaders.userAgentHeader, 'WeHTTP-Android/1.0');
        final resp = await req.close().timeout(const Duration(seconds: 10));
        final body = await resp.transform(utf8.decoder).join();
        if (resp.statusCode == 200) {
          final arr = jsonDecode(body) as List;
          final items = <_SearchResult>[];
          for (final item in arr) {
            if (item is Map) {
              final lat = double.tryParse('${item['lat']}');
              final lng = double.tryParse('${item['lon']}');
              final label = '${item['display_name'] ?? ''}';
              if (lat != null && lng != null && label.isNotEmpty) {
                items.add(_SearchResult(label: label, lat: lat, lng: lng));
              }
            }
          }
          if (mounted) {
            setState(() => _results = items);
            if (items.isEmpty) {
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(content: Text('Lokasi tidak ditemukan')),
              );
            }
          }
        }
      } finally {
        client.close(force: true);
      }
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
              content: Text('Gagal mencari alamat — cek koneksi internet')),
        );
      }
    } finally {
      if (mounted) setState(() => _searching = false);
    }
  }

  String _googleTileUrl(String layer) {
    final lyrs = switch (layer) {
      'satellite' => 's',
      'hybrid' => 'y',
      _ => 'm',
    };
    return 'https://mt{s}.google.com/vt/lyrs=$lyrs&x={x}&y={y}&z={z}';
  }

  Future<void> _showSaveDialog(Core core) async {
    final ctrl = TextEditingController();
    final p = Pal.of(context);
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.surface,
        title: Text('Simpan lokasi', style: TextStyle(color: p.text)),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '${core.mockLat.toStringAsFixed(6)}, ${core.mockLng.toStringAsFixed(6)}',
              style: mono.copyWith(color: p.muted, fontSize: 12),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: ctrl,
              autofocus: true,
              style: TextStyle(color: p.text, fontSize: 14),
              decoration: InputDecoration(
                hintText: 'Nama lokasi (mis. BPKP Pusat)',
                hintStyle: TextStyle(color: p.muted, fontSize: 13),
              ),
              onSubmitted: (v) => Navigator.pop(ctx, v),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text('Batal', style: TextStyle(color: p.muted)),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, ctrl.text),
            child: const Text('Simpan'),
          ),
        ],
      ),
    );
    ctrl.dispose();
    if (name != null && name.trim().isNotEmpty) {
      await core.saveLocationPreset(name, core.mockLat, core.mockLng);
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Tersimpan: ${name.trim()}')),
        );
      }
    }
  }

  Future<void> _showManualAltitudeDialog(Core core) async {
    final ctrl = TextEditingController(text: core.manualAltitude.toStringAsFixed(1));
    final p = Pal.of(context);
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.surface,
        title: Text('Atur Altitude Manual', style: TextStyle(color: p.text)),
        content: TextField(
          controller: ctrl,
          autofocus: true,
          keyboardType:
              const TextInputType.numberWithOptions(signed: true, decimal: true),
          style: mono.copyWith(color: p.text, fontSize: 15),
          decoration: const InputDecoration(
            labelText: 'Altitude (meter mdpl, -500..9000)',
          ),
          onSubmitted: (_) => Navigator.pop(ctx, true),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text('Batal', style: TextStyle(color: p.muted)),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Terapkan'),
          ),
        ],
      ),
    );
    if (ok == true) {
      final v = double.tryParse(ctrl.text.trim().replaceAll(',', '.'));
      if (v != null) {
        await core.setManualAltitude(v);
      }
    }
    ctrl.dispose();
  }

  Future<void> _showParamsDialog(Core core) async {
    final accCtrl =
        TextEditingController(text: core.mockAccuracy.toStringAsFixed(0));
    final jitCtrl =
        TextEditingController(text: core.mockJitterMeters.toStringAsFixed(1));
    final intCtrl = TextEditingController(
        text: (core.mockIntervalMs / 1000.0).toStringAsFixed(1));
    final p = Pal.of(context);
    final saved = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        backgroundColor: p.surface,
        title: Text('Parameter GPS', style: TextStyle(color: p.text)),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: accCtrl,
              keyboardType:
                  const TextInputType.numberWithOptions(decimal: true),
              style: mono.copyWith(color: p.text, fontSize: 14),
              decoration:
                  const InputDecoration(labelText: 'Akurasi (meter, 1–200)'),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: jitCtrl,
              keyboardType:
                  const TextInputType.numberWithOptions(decimal: true),
              style: mono.copyWith(color: p.text, fontSize: 14),
              decoration: const InputDecoration(
                  labelText: 'Radius jitter (±meter, 0–100)'),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: intCtrl,
              keyboardType:
                  const TextInputType.numberWithOptions(decimal: true),
              style: mono.copyWith(color: p.text, fontSize: 14),
              decoration: const InputDecoration(
                  labelText: 'Interval update (detik, 0.3–10)'),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text('Batal', style: TextStyle(color: p.muted)),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Terapkan'),
          ),
        ],
      ),
    );
    if (saved == true) {
      final acc = double.tryParse(accCtrl.text.trim()) ?? core.mockAccuracy;
      final jit = double.tryParse(jitCtrl.text.trim()) ?? core.mockJitterMeters;
      final sec =
          double.tryParse(intCtrl.text.trim()) ?? (core.mockIntervalMs / 1000.0);
      await core.setMockOptions(
        accuracy: acc,
        jitterMeters: jit,
        intervalMs: (sec * 1000).round(),
      );
    }
    accCtrl.dispose();
    jitCtrl.dispose();
    intCtrl.dispose();
  }

  Future<void> _showApiAddressDialog(Core core) async {
    final placeCtrl = TextEditingController(text: core.apiLocPlace);
    final poiCtrl = TextEditingController(text: core.apiLocPoi);
    final cityCtrl = TextEditingController(text: core.apiLocCity);
    final provCtrl = TextEditingController(text: core.apiLocProvince);
    final addrCtrl = TextEditingController(text: core.apiLocAddress);
    final p = Pal.of(context);
    var poiMode = core.apiLocPoiMode;
    var reloading = false;
    const modes = <(String, String)>[
      ('auto', 'Auto'),
      ('place', 'Tempat'),
      ('district', 'Kecamatan'),
      ('city', 'Kota'),
    ];
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDlg) => AlertDialog(
          backgroundColor: p.surface,
          title: Row(
            children: [
              Expanded(
                child: Text('Alamat API Location',
                    style: TextStyle(color: p.text)),
              ),
              if (core.apiLocSource.isNotEmpty)
                Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
                  decoration: BoxDecoration(
                    color: Pal.blue.withValues(alpha: 0.16),
                    borderRadius: BorderRadius.circular(6),
                  ),
                  child: Text(
                    core.apiLocSource,
                    style: const TextStyle(
                      color: Pal.lightBlue,
                      fontSize: 10.5,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
            ],
          ),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Mode POI Auto (deteksi mode_presensi): 1 (WFH) → Kecamatan, 2 (DL) → Kota, 0/3/6/7 (WFO/DLDK/Translok) → Nama Tempat.',
                  style: TextStyle(color: p.muted, fontSize: 11.5),
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: modes
                      .map(
                        (m) => ChoiceChip(
                          label: Text(m.$2,
                              style: const TextStyle(fontSize: 11.5)),
                          selected: poiMode == m.$1,
                          visualDensity: VisualDensity.compact,
                          onSelected: (_) => setDlg(() => poiMode = m.$1),
                        ),
                      )
                      .toList(),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: placeCtrl,
                  style: TextStyle(color: p.text, fontSize: 13.5),
                  decoration: const InputDecoration(
                    labelText: 'Nama Tempat / Kantor (WFO / DLDK / Translok)',
                    hintText: 'Contoh: Kantor Wali Kota Batam / Ruko Greenland',
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: poiCtrl,
                  style: TextStyle(color: p.text, fontSize: 13.5),
                  decoration: const InputDecoration(
                    labelText: 'Kecamatan (WFH)',
                    hintText: 'Contoh: Kecamatan Batam Kota / Sekupang',
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: cityCtrl,
                  style: TextStyle(color: p.text, fontSize: 13.5),
                  decoration: const InputDecoration(
                    labelText: 'Kota / Kabupaten (DL)',
                    hintText: 'Contoh: Kota Batam',
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: provCtrl,
                  style: TextStyle(color: p.text, fontSize: 13.5),
                  decoration: const InputDecoration(
                    labelText: 'Provinsi',
                    hintText: 'Contoh: Kepulauan Riau',
                  ),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: addrCtrl,
                  maxLines: 2,
                  style: TextStyle(color: p.text, fontSize: 13),
                  decoration: const InputDecoration(
                    labelText: 'Alamat Lengkap (alamat / address)',
                    hintText: 'Contoh: Jl. Engku Putri, Batam Kota, Kota Batam',
                  ),
                ),
                const SizedBox(height: 10),
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton.icon(
                    onPressed: reloading
                        ? null
                        : () async {
                            setDlg(() => reloading = true);
                            await core.fetchAddressForCurrentCoords();
                            if (!ctx.mounted) return;
                            placeCtrl.text = core.apiLocPlace;
                            poiCtrl.text = core.apiLocPoi;
                            cityCtrl.text = core.apiLocCity;
                            provCtrl.text = core.apiLocProvince;
                            addrCtrl.text = core.apiLocAddress;
                            setDlg(() => reloading = false);
                          },
                    icon: reloading
                        ? const SizedBox(
                            width: 14,
                            height: 14,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.my_location_rounded, size: 16),
                    label: Text(
                      reloading ? 'Mengambil…' : 'Ambil ulang dari pin peta',
                      style: const TextStyle(fontSize: 12),
                    ),
                  ),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Batal'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Simpan'),
            ),
          ],
        ),
      ),
    );
    if (ok == true) {
      await core.setApiLocationOptions(
        poiMode: poiMode,
        place: placeCtrl.text,
        poi: poiCtrl.text,
        city: cityCtrl.text,
        province: provCtrl.text,
        address: addrCtrl.text,
      );
    }
    placeCtrl.dispose();
    poiCtrl.dispose();
    cityCtrl.dispose();
    provCtrl.dispose();
    addrCtrl.dispose();
  }

  Future<void> _showApiHostsDialog(Core core) async {
    final hostCtrl = TextEditingController();
    final p = Pal.of(context);
    var hosts = List<String>.from(core.apiLocHosts);
    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDlg) => AlertDialog(
          backgroundColor: p.surface,
          title: Text('Filter Host API', style: TextStyle(color: p.text)),
          content: SizedBox(
            width: double.maxFinite,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Kosongkan agar berlaku untuk semua host yang mengirim lat & long. Mendukung wildcard seperti *.example.go.id.',
                  style: TextStyle(color: p.muted, fontSize: 12),
                ),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Expanded(
                      child: TextField(
                        controller: hostCtrl,
                        style: mono.copyWith(color: p.text, fontSize: 13),
                        decoration: const InputDecoration(
                          hintText: 'api.example.com',
                          isDense: true,
                        ),
                        onSubmitted: (v) {
                          final cleaned = v.trim().toLowerCase();
                          if (cleaned.isNotEmpty && !hosts.contains(cleaned)) {
                            setDlg(() => hosts.add(cleaned));
                            hostCtrl.clear();
                          }
                        },
                      ),
                    ),
                    const SizedBox(width: 6),
                    FilledButton(
                      onPressed: () {
                        final cleaned = hostCtrl.text.trim().toLowerCase();
                        if (cleaned.isNotEmpty && !hosts.contains(cleaned)) {
                          setDlg(() => hosts.add(cleaned));
                          hostCtrl.clear();
                        }
                      },
                      child: const Text('Tambah'),
                    ),
                  ],
                ),
                const SizedBox(height: 10),
                if (hosts.isEmpty)
                  Text(
                    'Saat ini: Semua host (otomatis deteksi lat + long)',
                    style: TextStyle(
                      color: Pal.green,
                      fontSize: 12,
                      fontWeight: FontWeight.w600,
                    ),
                  )
                else
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      for (final h in hosts)
                        InputChip(
                          label: Text(h, style: mono.copyWith(fontSize: 11.5)),
                          onDeleted: () => setDlg(() => hosts.remove(h)),
                        ),
                    ],
                  ),
              ],
            ),
          ),
          actions: [
            if (hosts.isNotEmpty)
              TextButton(
                onPressed: () => setDlg(() => hosts.clear()),
                child: const Text('Semua Host'),
              ),
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Batal'),
            ),
            FilledButton(
              onPressed: () async {
                await core.setApiLocationOptions(hosts: hosts);
                if (ctx.mounted) Navigator.pop(ctx);
              },
              child: const Text('Simpan'),
            ),
          ],
        ),
      ),
    );
    hostCtrl.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);

    final point = LatLng(core.mockLat, core.mockLng);
    final isMockActive = core.anyLocationMockActive;
    final needsSetup = !core.apiLocEnabled &&
        (!core.hasLocationPermission || !core.isMockAppSelected);

    SavedLocation? activePreset;
    for (final loc in core.savedLocations) {
      if ((loc.lat - core.mockLat).abs() < 1e-5 &&
          (loc.lng - core.mockLng).abs() < 1e-5) {
        activePreset = loc;
        break;
      }
    }

    return Stack(
      children: [
        // 1. Full-screen Google Maps Tile Canvas
        Positioned.fill(
          child: FlutterMap(
            mapController: _mapCtrl,
            options: MapOptions(
              initialCenter: point,
              initialZoom: 16,
              minZoom: 3,
              maxZoom: 20,
              onTap: (_, tapped) {
                FocusScope.of(context).unfocus();
                if (_showLayerPicker) setState(() => _showLayerPicker = false);
                core.setMockCoords(tapped.latitude, tapped.longitude);
              },
            ),
            children: [
              TileLayer(
                urlTemplate: _googleTileUrl(core.mapLayer),
                subdomains: const ['0', '1', '2', '3'],
                userAgentPackageName: 'id.reqscope.reqscope_mobile',
                maxNativeZoom: 20,
              ),
              CircleLayer(
                circles: [
                  CircleMarker(
                    point: point,
                    radius: (core.mockAccuracy +
                            (core.mockJitterEnabled
                                ? core.mockJitterMeters
                                : 0))
                        .clamp(5.0, 250.0),
                    useRadiusInMeter: true,
                    color: (isMockActive ? Pal.green : Pal.pop)
                        .withValues(alpha: 0.16),
                    borderColor: (isMockActive ? Pal.green : Pal.pop)
                        .withValues(alpha: 0.75),
                    borderStrokeWidth: 1.5,
                  ),
                ],
              ),
              MarkerLayer(
                markers: [
                  Marker(
                    point: point,
                    width: 44,
                    height: 44,
                    alignment: Alignment.topCenter,
                    child: Icon(
                      Icons.location_on,
                      size: 44,
                      color: isMockActive ? Pal.green : Pal.pop,
                      shadows: const [
                        Shadow(
                          color: Colors.black54,
                          blurRadius: 8,
                          offset: Offset(0, 3),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),

        // 2. Floating Top Search Bar + Status + Optional Setup Banner
        Positioned(
          top: 12,
          left: 12,
          right: 12,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              // Floating Search + Status Bar
              Container(
                decoration: BoxDecoration(
                  color: p.surface.withValues(alpha: 0.96),
                  borderRadius: BorderRadius.circular(14),
                  border: Border.all(color: p.border),
                  boxShadow: const [
                    BoxShadow(
                      color: Colors.black38,
                      blurRadius: 12,
                      offset: Offset(0, 4),
                    ),
                  ],
                ),
                padding: const EdgeInsets.fromLTRB(12, 4, 8, 4),
                child: Row(
                  children: [
                    Icon(Icons.search_rounded, color: p.muted, size: 20),
                    const SizedBox(width: 8),
                    Expanded(
                      child: TextField(
                        controller: _searchCtrl,
                        style: TextStyle(color: p.text, fontSize: 13.5),
                        textInputAction: TextInputAction.search,
                        onSubmitted: (_) => _runSearch(core),
                        onChanged: (_) => setState(() {}),
                        decoration: InputDecoration(
                          isDense: true,
                          filled: false,
                          border: InputBorder.none,
                          enabledBorder: InputBorder.none,
                          focusedBorder: InputBorder.none,
                          contentPadding:
                              const EdgeInsets.symmetric(vertical: 10),
                          hintText: 'Cari alamat, lat,lng, atau link Maps…',
                          hintStyle: TextStyle(color: p.muted, fontSize: 13),
                        ),
                      ),
                    ),
                    if (_searching)
                      const Padding(
                        padding: EdgeInsets.symmetric(horizontal: 6),
                        child: SizedBox(
                          width: 15,
                          height: 15,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        ),
                      )
                    else if (_searchCtrl.text.isNotEmpty)
                      IconButton(
                        visualDensity: VisualDensity.compact,
                        padding: EdgeInsets.zero,
                        constraints:
                            const BoxConstraints(minWidth: 30, minHeight: 30),
                        icon: Icon(Icons.close, size: 17, color: p.muted),
                        onPressed: () {
                          _searchCtrl.clear();
                          setState(() => _results = const []);
                        },
                      ),
                    const SizedBox(width: 4),
                    _StatusPill(
                      running: isMockActive,
                      label: core.apiLocEnabled && core.mockLocRunning
                          ? 'API+GPS'
                          : core.apiLocEnabled
                              ? 'API ON'
                              : core.mockLocRunning
                                  ? 'GPS ON'
                                  : 'OFF',
                    ),
                  ],
                ),
              ),

              // Floating search results
              if (_results.isNotEmpty) ...[
                const SizedBox(height: 6),
                Container(
                  decoration: BoxDecoration(
                    color: p.surface.withValues(alpha: 0.98),
                    borderRadius: BorderRadius.circular(12),
                    border: Border.all(color: p.border),
                    boxShadow: const [
                      BoxShadow(
                        color: Colors.black38,
                        blurRadius: 12,
                        offset: Offset(0, 4),
                      ),
                    ],
                  ),
                  child: Column(
                    children: _results.asMap().entries.map((entry) {
                      final r = entry.value;
                      return Column(children: [
                        if (entry.key > 0) Divider(height: 1, color: p.border),
                        InkWell(
                          onTap: () {
                            setState(() => _results = const []);
                            FocusScope.of(context).unfocus();
                            _moveTo(
                              core,
                              r.lat,
                              r.lng,
                              zoom: 17,
                              placeName: r.label.split(',').first.trim(),
                            );
                          },
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 12, vertical: 10),
                            child: Row(children: [
                              const Icon(Icons.place_outlined,
                                  size: 16, color: Pal.pop),
                              const SizedBox(width: 8),
                              Expanded(
                                child: Text(
                                  r.label,
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                  style:
                                      TextStyle(color: p.text, fontSize: 12.5),
                                ),
                              ),
                            ]),
                          ),
                        ),
                      ]);
                    }).toList(),
                  ),
                ),
              ],

              // Floating compact setup warning banner
              if (needsSetup) ...[
                const SizedBox(height: 8),
                Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
                  decoration: BoxDecoration(
                    color: p.surface.withValues(alpha: 0.96),
                    borderRadius: BorderRadius.circular(12),
                    border:
                        Border.all(color: Pal.warn.withValues(alpha: 0.7)),
                    boxShadow: const [
                      BoxShadow(
                        color: Colors.black26,
                        blurRadius: 8,
                        offset: Offset(0, 3),
                      ),
                    ],
                  ),
                  child: Row(children: [
                    const Icon(Icons.warning_amber_rounded,
                        color: Pal.warn, size: 19),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        !core.hasLocationPermission
                            ? 'Izin lokasi belum aktif'
                            : 'Pilih We HTTP di Developer Options',
                        style: TextStyle(
                          color: p.text,
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    const SizedBox(width: 8),
                    FilledButton(
                      style: FilledButton.styleFrom(
                        backgroundColor: Pal.warn,
                        foregroundColor: const Color(0xFF1E2028),
                        padding: const EdgeInsets.symmetric(
                            horizontal: 10, vertical: 6),
                        minimumSize: const Size(0, 30),
                        shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(8)),
                      ),
                      onPressed: () {
                        if (!core.hasLocationPermission) {
                          core.requestLocationPermission();
                        } else {
                          core.openDeveloperSettings();
                        }
                      },
                      child: Text(
                        !core.hasLocationPermission ? 'Izinkan' : 'Setting',
                        style: const TextStyle(
                            fontSize: 11.5, fontWeight: FontWeight.w800),
                      ),
                    ),
                  ]),
                ),
              ],

              if (core.mockLocError != null) ...[
                const SizedBox(height: 6),
                Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  decoration: BoxDecoration(
                    color: p.surface.withValues(alpha: 0.96),
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(color: Pal.red.withValues(alpha: 0.7)),
                  ),
                  child: Row(children: [
                    const Icon(Icons.error_outline, color: Pal.red, size: 17),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        core.mockLocError!,
                        style: TextStyle(color: p.text, fontSize: 12),
                      ),
                    ),
                  ]),
                ),
              ],
            ],
          ),
        ),

        // 3. Floating Right Map Controls (Layers, Locate, Zoom)
        Positioned(
          top: needsSetup ? 128 : 74,
          right: 12,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (_showLayerPicker) ...[
                    Container(
                      margin: const EdgeInsets.only(right: 6),
                      padding: const EdgeInsets.all(3),
                      decoration: BoxDecoration(
                        color: p.surface.withValues(alpha: 0.96),
                        borderRadius: BorderRadius.circular(10),
                        border: Border.all(color: p.border),
                        boxShadow: const [
                          BoxShadow(
                            color: Colors.black38,
                            blurRadius: 8,
                            offset: Offset(0, 3),
                          ),
                        ],
                      ),
                      child: Row(mainAxisSize: MainAxisSize.min, children: [
                        _LayerChip(
                          label: 'Road',
                          selected: core.mapLayer == 'road',
                          onTap: () => core.setMapLayer('road'),
                        ),
                        _LayerChip(
                          label: 'Sat',
                          selected: core.mapLayer == 'satellite',
                          onTap: () => core.setMapLayer('satellite'),
                        ),
                        _LayerChip(
                          label: 'Hybrid',
                          selected: core.mapLayer == 'hybrid',
                          onTap: () => core.setMapLayer('hybrid'),
                        ),
                      ]),
                    ),
                  ],
                  _FloatingMapBtn(
                    icon: Icons.layers_outlined,
                    tooltip: 'Layer peta (Road / Sat / Hybrid)',
                    active: _showLayerPicker,
                    onTap: () =>
                        setState(() => _showLayerPicker = !_showLayerPicker),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              _FloatingMapBtn(
                icon: Icons.my_location_rounded,
                tooltip: 'Lokasi GPS saat ini',
                loading: _locating,
                onTap: () async {
                  if (_locating) return;
                  setState(() => _locating = true);
                  try {
                    final cur = await core.getCurrentLocation();
                    if (cur != null) {
                      _moveTo(core, cur.$1, cur.$2, zoom: 17);
                    } else if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(
                          content: Text(
                            core.mockLocRunning
                                ? 'Matikan Mock Location dulu untuk membaca GPS asli'
                                : 'Lokasi GPS belum didapat. Pastikan GPS HP aktif.',
                          ),
                        ),
                      );
                    }
                  } finally {
                    if (mounted) setState(() => _locating = false);
                  }
                },
              ),
              const SizedBox(height: 8),
              _FloatingMapBtn(
                icon: Icons.add,
                tooltip: 'Zoom in',
                onTap: () {
                  try {
                    _mapCtrl.move(_mapCtrl.camera.center,
                        (_mapCtrl.camera.zoom + 1).clamp(3, 20));
                  } catch (_) {}
                },
              ),
              const SizedBox(height: 6),
              _FloatingMapBtn(
                icon: Icons.remove,
                tooltip: 'Zoom out',
                onTap: () {
                  try {
                    _mapCtrl.move(_mapCtrl.camera.center,
                        (_mapCtrl.camera.zoom - 1).clamp(3, 20));
                  } catch (_) {}
                },
              ),
            ],
          ),
        ),

        // 4. Draggable Bottom Sheet (Ride-hailing style control sheet)
        DraggableScrollableSheet(
          initialChildSize: 0.45,
          minChildSize: 0.24,
          maxChildSize: 0.88,
          snap: true,
          snapSizes: const [0.24, 0.45, 0.88],
          builder: (context, scrollController) {
            return Container(
              decoration: BoxDecoration(
                color: p.surface,
                borderRadius:
                    const BorderRadius.vertical(top: Radius.circular(22)),
                border: Border(top: BorderSide(color: p.border)),
                boxShadow: const [
                  BoxShadow(
                    color: Colors.black45,
                    blurRadius: 18,
                    offset: Offset(0, -4),
                  ),
                ],
              ),
              child: ListView(
                controller: scrollController,
                padding: const EdgeInsets.fromLTRB(16, 10, 16, 24),
                children: [
                  // Drag handle
                  Center(
                    child: Container(
                      width: 40,
                      height: 4,
                      decoration: BoxDecoration(
                        color: p.muted.withValues(alpha: 0.45),
                        borderRadius: BorderRadius.circular(99),
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),

                  // Location title + coordinates + quick copy & save
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.center,
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              activePreset?.name ?? 'Titik Pin Peta',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: p.text,
                                fontSize: 17,
                                fontWeight: FontWeight.w800,
                                letterSpacing: -0.2,
                              ),
                            ),
                            const SizedBox(height: 2),
                            GestureDetector(
                              onTap: () {
                                final txt =
                                    '${core.mockLat.toStringAsFixed(6)}, ${core.mockLng.toStringAsFixed(6)}';
                                Clipboard.setData(ClipboardData(text: txt));
                                ScaffoldMessenger.of(context).showSnackBar(
                                  SnackBar(
                                      content: Text('Koordinat disalin: $txt')),
                                );
                              },
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Text(
                                    '${core.mockLat.toStringAsFixed(6)}, ${core.mockLng.toStringAsFixed(6)}',
                                    style: mono.copyWith(
                                        color: p.muted, fontSize: 12),
                                  ),
                                  const SizedBox(width: 5),
                                  Icon(Icons.copy_rounded,
                                      size: 13, color: p.muted),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                      OutlinedButton.icon(
                        style: OutlinedButton.styleFrom(
                          foregroundColor: p.text,
                          side: BorderSide(color: p.border),
                          padding: const EdgeInsets.symmetric(
                              horizontal: 10, vertical: 7),
                          minimumSize: const Size(0, 34),
                          shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(10)),
                        ),
                        icon: const Icon(Icons.star_border_rounded, size: 17),
                        label: const Text('Simpan',
                            style: TextStyle(
                                fontSize: 12, fontWeight: FontWeight.w700)),
                        onPressed: () => _showSaveDialog(core),
                      ),
                    ],
                  ),
                  const SizedBox(height: 12),

                  // Altitude Mode Pills (Otomatis | GPS Asli | Manual)
                  Row(
                    children: [
                      _ModePill(
                        icon: Icons.terrain_rounded,
                        label: 'Otomatis',
                        selected: core.mockAltitudeMode == 'auto',
                        onTap: () => core.setMockAltitudeMode('auto'),
                      ),
                      const SizedBox(width: 8),
                      _ModePill(
                        icon: Icons.gps_fixed_rounded,
                        label: 'GPS Asli',
                        selected: core.mockAltitudeMode == 'real',
                        onTap: () => core.setMockAltitudeMode('real'),
                      ),
                      const SizedBox(width: 8),
                      _ModePill(
                        icon: Icons.tune_rounded,
                        label: 'Manual',
                        selected: core.mockAltitudeMode == 'manual',
                        onTap: () => core.setMockAltitudeMode('manual'),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),

                  // Live Altitude & GPS Telemetry Info Card
                  Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: p.lowlight,
                      borderRadius: BorderRadius.circular(14),
                      border: Border.all(
                        color: core.mockLocRunning
                            ? Pal.green.withValues(alpha: 0.45)
                            : p.border,
                      ),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Container(
                              width: 34,
                              height: 34,
                              decoration: BoxDecoration(
                                color: Pal.blue.withValues(alpha: 0.16),
                                borderRadius: BorderRadius.circular(10),
                              ),
                              child: const Icon(
                                Icons.height_rounded,
                                color: Pal.blue,
                                size: 20,
                              ),
                            ),
                            const SizedBox(width: 10),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Row(children: [
                                    Text(
                                      'Altitude',
                                      style: TextStyle(
                                        color: p.text,
                                        fontSize: 13,
                                        fontWeight: FontWeight.w800,
                                      ),
                                    ),
                                    const SizedBox(width: 6),
                                    Container(
                                      padding: const EdgeInsets.symmetric(
                                          horizontal: 6, vertical: 2),
                                      decoration: BoxDecoration(
                                        color: Pal.blue.withValues(alpha: 0.18),
                                        borderRadius: BorderRadius.circular(6),
                                      ),
                                      child: Text(
                                        core.altitudeSourceLabel,
                                        style: const TextStyle(
                                          color: Color(0xFF7FA4FF),
                                          fontSize: 10.5,
                                          fontWeight: FontWeight.w700,
                                        ),
                                      ),
                                    ),
                                  ]),
                                  const SizedBox(height: 2),
                                  Text(
                                    core.altitudeDetailText,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style:
                                        TextStyle(color: p.muted, fontSize: 11.5),
                                  ),
                                ],
                              ),
                            ),
                            const SizedBox(width: 8),
                            if (core.fetchingElevation &&
                                core.mockAltitudeMode == 'auto')
                              const SizedBox(
                                width: 16,
                                height: 16,
                                child:
                                    CircularProgressIndicator(strokeWidth: 2),
                              )
                            else
                              Column(
                                crossAxisAlignment: CrossAxisAlignment.end,
                                children: [
                                  Text(
                                    '${core.mockAltitude.toStringAsFixed(1)} m',
                                    style: mono.copyWith(
                                      color: p.text,
                                      fontSize: 15,
                                      fontWeight: FontWeight.w800,
                                    ),
                                  ),
                                  Text(
                                    'mdpl',
                                    style: TextStyle(
                                      color: p.muted,
                                      fontSize: 10.5,
                                    ),
                                  ),
                                ],
                              ),
                            if (core.mockAltitudeMode == 'real') ...[
                              const SizedBox(width: 4),
                              IconButton(
                                visualDensity: VisualDensity.compact,
                                tooltip: 'Refresh altitude GPS asli',
                                icon: Icon(Icons.refresh_rounded,
                                    size: 18, color: p.muted),
                                onPressed: () => core.refreshRealGpsAltitude(
                                    requestIfNeeded: true),
                              ),
                            ],
                          ],
                        ),

                        // Manual stepper (inspired by reference -5 | Value | +5 bar)
                        if (core.mockAltitudeMode == 'manual') ...[
                          const SizedBox(height: 10),
                          Container(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 6, vertical: 4),
                            decoration: BoxDecoration(
                              color: p.surface,
                              borderRadius: BorderRadius.circular(10),
                              border: Border.all(color: p.border),
                            ),
                            child: Row(
                              children: [
                                _StepperBtn(
                                  label: '-5',
                                  onTap: () => core.setManualAltitude(
                                      core.manualAltitude - 5),
                                ),
                                const SizedBox(width: 4),
                                _StepperBtn(
                                  label: '-1',
                                  onTap: () => core.setManualAltitude(
                                      core.manualAltitude - 1),
                                ),
                                Expanded(
                                  child: InkWell(
                                    onTap: () => _showManualAltitudeDialog(core),
                                    borderRadius: BorderRadius.circular(8),
                                    child: Padding(
                                      padding: const EdgeInsets.symmetric(
                                          vertical: 6),
                                      child: Column(
                                        children: [
                                          Text(
                                            '${core.manualAltitude.toStringAsFixed(1)} m',
                                            style: mono.copyWith(
                                              color: p.text,
                                              fontSize: 13.5,
                                              fontWeight: FontWeight.w800,
                                            ),
                                          ),
                                          Text(
                                            'Ketuk untuk ketik angka',
                                            style: TextStyle(
                                              color: p.muted,
                                              fontSize: 10,
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                                _StepperBtn(
                                  label: '+1',
                                  onTap: () => core.setManualAltitude(
                                      core.manualAltitude + 1),
                                ),
                                const SizedBox(width: 4),
                                _StepperBtn(
                                  label: '+5',
                                  onTap: () => core.setManualAltitude(
                                      core.manualAltitude + 5),
                                ),
                              ],
                            ),
                          ),
                        ],

                        const SizedBox(height: 10),
                        Divider(height: 1, color: p.border),
                        const SizedBox(height: 8),

                        // Compact GPS telemetry info row
                        Row(
                          children: [
                            Expanded(
                              child: _InfoMetric(
                                label: 'Akurasi',
                                value: '±${core.mockAccuracy.toStringAsFixed(0)} m',
                                onTap: () => _showParamsDialog(core),
                              ),
                            ),
                            Expanded(
                              child: _InfoMetric(
                                label: 'Jitter',
                                value: core.mockJitterEnabled
                                    ? '±${core.mockJitterMeters.toStringAsFixed(1)} m'
                                    : 'OFF',
                                onTap: () => _showParamsDialog(core),
                              ),
                            ),
                            Expanded(
                              child: _InfoMetric(
                                label: 'Interval',
                                value:
                                    '${(core.mockIntervalMs / 1000.0).toStringAsFixed(1)} s',
                                onTap: () => _showParamsDialog(core),
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),

                  const SizedBox(height: 12),

                  // API Proxy Location Override Card (NO Developer Mode needed!)
                  Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: p.lowlight,
                      borderRadius: BorderRadius.circular(14),
                      border: Border.all(
                        color: core.apiLocEnabled
                            ? Pal.green.withValues(alpha: 0.55)
                            : p.border,
                        width: core.apiLocEnabled ? 1.3 : 1,
                      ),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Container(
                              width: 34,
                              height: 34,
                              decoration: BoxDecoration(
                                color: (core.apiLocEnabled
                                        ? Pal.green
                                        : Pal.blue)
                                    .withValues(alpha: 0.16),
                                borderRadius: BorderRadius.circular(10),
                              ),
                              child: Icon(
                                Icons.http_rounded,
                                color: core.apiLocEnabled
                                    ? Pal.green
                                    : Pal.lightBlue,
                                size: 20,
                              ),
                            ),
                            const SizedBox(width: 10),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    'Mock via API Proxy',
                                    style: TextStyle(
                                      color: p.text,
                                      fontSize: 13.5,
                                      fontWeight: FontWeight.w800,
                                    ),
                                  ),
                                  Text(
                                    'Tanpa Developer Mode · Deteksi otomatis lat/long di HTTP API',
                                    style:
                                        TextStyle(color: p.muted, fontSize: 11),
                                  ),
                                ],
                              ),
                            ),
                            Switch(
                              value: core.apiLocEnabled,
                              activeThumbColor: Pal.green,
                              onChanged: (v) => core.setApiLocationEnabled(v),
                            ),
                          ],
                        ),
                        if (core.apiLocEnabled && !core.vpnOn) ...[
                          const SizedBox(height: 8),
                          Container(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 10, vertical: 7),
                            decoration: BoxDecoration(
                              color: Pal.warn.withValues(alpha: 0.12),
                              borderRadius: BorderRadius.circular(8),
                              border: Border.all(
                                  color: Pal.warn.withValues(alpha: 0.45)),
                            ),
                            child: Row(
                              children: [
                                const Icon(Icons.info_outline_rounded,
                                    size: 15, color: Pal.warn),
                                const SizedBox(width: 7),
                                Expanded(
                                  child: Text(
                                    'Nyalakan Intercept (VPN) agar request API lokasi dicegat otomatis.',
                                    style:
                                        TextStyle(color: p.text, fontSize: 11.5),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ],
                        const SizedBox(height: 10),
                        Wrap(
                          spacing: 6,
                          runSpacing: 6,
                          children: [
                            FilterChip(
                              label: const Text('Altitude',
                                  style: TextStyle(fontSize: 11.5)),
                              selected: core.apiLocOverrideAltitude,
                              visualDensity: VisualDensity.compact,
                              onSelected: (v) => core.setApiLocationOptions(
                                  overrideAltitude: v),
                            ),
                            FilterChip(
                              label: const Text('Akurasi',
                                  style: TextStyle(fontSize: 11.5)),
                              selected: core.apiLocOverrideAccuracy,
                              visualDensity: VisualDensity.compact,
                              onSelected: (v) => core.setApiLocationOptions(
                                  overrideAccuracy: v),
                            ),
                            FilterChip(
                              label: const Text('Alamat & POI',
                                  style: TextStyle(fontSize: 11.5)),
                              selected: core.apiLocOverrideAddress,
                              visualDensity: VisualDensity.compact,
                              onSelected: (v) => core.setApiLocationOptions(
                                  overrideAddress: v),
                            ),
                          ],
                        ),
                        if (core.apiLocOverrideAddress) ...[
                          const SizedBox(height: 8),
                          InkWell(
                            borderRadius: BorderRadius.circular(8),
                            onTap: () => _showApiAddressDialog(core),
                            child: Container(
                              padding: const EdgeInsets.symmetric(
                                  horizontal: 10, vertical: 7),
                              decoration: BoxDecoration(
                                color: p.surface,
                                borderRadius: BorderRadius.circular(8),
                                border: Border.all(color: p.border),
                              ),
                              child: Row(
                                children: [
                                  Icon(Icons.location_city_rounded,
                                      size: 15, color: p.muted),
                                  const SizedBox(width: 7),
                                  Expanded(
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: [
                                        Text(
                                          core.fetchingAddress
                                              ? 'Mengambil alamat dari koordinat…'
                                              : [
                                                  core.apiLocPlace,
                                                  core.apiLocPoi,
                                                  core.apiLocCity,
                                                  core.apiLocProvince,
                                                ]
                                                      .where(
                                                          (s) => s.isNotEmpty)
                                                      .isEmpty
                                                  ? 'Ketuk untuk isi Tempat / Kecamatan / Kota / Alamat'
                                                  : {
                                                      if (core.apiLocPlace
                                                          .isNotEmpty)
                                                        core.apiLocPlace,
                                                      if (core.apiLocPoi
                                                          .isNotEmpty)
                                                        core.apiLocPoi,
                                                      if (core.apiLocCity
                                                          .isNotEmpty)
                                                        core.apiLocCity,
                                                      if (core.apiLocProvince
                                                          .isNotEmpty)
                                                        core.apiLocProvince,
                                                    }.join(' · '),
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            color: p.text,
                                            fontSize: 11.5,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        if (!core.fetchingAddress &&
                                            core.apiLocAddress.isNotEmpty) ...[
                                          const SizedBox(height: 2),
                                          Text(
                                            core.apiLocAddress,
                                            maxLines: 1,
                                            overflow: TextOverflow.ellipsis,
                                            style: TextStyle(
                                                color: p.muted, fontSize: 10.5),
                                          ),
                                        ],
                                      ],
                                    ),
                                  ),
                                  const SizedBox(width: 4),
                                  if (core.fetchingAddress)
                                    const SizedBox(
                                      width: 14,
                                      height: 14,
                                      child: CircularProgressIndicator(
                                          strokeWidth: 1.8),
                                    )
                                  else
                                    InkWell(
                                      borderRadius: BorderRadius.circular(6),
                                      onTap: () =>
                                          core.fetchAddressForCurrentCoords(),
                                      child: Padding(
                                        padding: const EdgeInsets.all(4),
                                        child: Icon(Icons.refresh_rounded,
                                            size: 15, color: p.muted),
                                      ),
                                    ),
                                  const SizedBox(width: 2),
                                  Icon(Icons.edit_outlined,
                                      size: 14, color: p.muted),
                                ],
                              ),
                            ),
                          ),
                        ],
                        const SizedBox(height: 6),
                        InkWell(
                          borderRadius: BorderRadius.circular(8),
                          onTap: () => _showApiHostsDialog(core),
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 2, vertical: 4),
                            child: Row(
                              children: [
                                Icon(Icons.dns_outlined,
                                    size: 14, color: p.muted),
                                const SizedBox(width: 6),
                                Expanded(
                                  child: Text(
                                    core.apiLocHosts.isEmpty
                                        ? 'Target host: Semua host (otomatis)'
                                        : 'Target host: ${core.apiLocHosts.join(', ')}',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                        color: p.muted, fontSize: 11.5),
                                  ),
                                ),
                                Text(
                                  'Filter',
                                  style: const TextStyle(
                                    color: Pal.lightBlue,
                                    fontSize: 11.5,
                                    fontWeight: FontWeight.w700,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),

                  const SizedBox(height: 12),

                  // Secondary GPS Mock Location (Developer Mode) CTA button
                  SizedBox(
                    width: double.infinity,
                    child: FilledButton.icon(
                      style: FilledButton.styleFrom(
                        backgroundColor:
                            core.mockLocRunning ? Pal.red : Pal.pop,
                        foregroundColor: Colors.white,
                        padding: const EdgeInsets.symmetric(vertical: 14),
                        shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(14)),
                      ),
                      icon: Icon(
                          core.mockLocRunning
                              ? Icons.stop_rounded
                              : Icons.play_arrow_rounded,
                          size: 21),
                      label: Text(
                        core.mockLocRunning
                            ? 'Stop Mock Location'
                            : 'Start Mock Location',
                        style: const TextStyle(
                            fontSize: 14.5, fontWeight: FontWeight.w800),
                      ),
                      onPressed: () async {
                        if (core.mockLocRunning) {
                          await core.stopMockLocation();
                        } else {
                          final err = await core.startMockLocation();
                          if (err != null && context.mounted) {
                            ScaffoldMessenger.of(context)
                                .showSnackBar(SnackBar(content: Text(err)));
                          }
                        }
                      },
                    ),
                  ),

                  const SizedBox(height: 20),

                  // Saved Locations section (revealed cleanly as user drags up)
                  Row(children: [
                    const Expanded(child: SectionLabel('SAVED LOCATIONS')),
                    Text(
                      '${core.savedLocations.length} PRESET',
                      style: TextStyle(
                        color: p.muted,
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 0.6,
                      ),
                    ),
                  ]),
                  const SizedBox(height: 8),
                  if (core.savedLocations.isEmpty)
                    Container(
                      padding: const EdgeInsets.all(14),
                      decoration: BoxDecoration(
                        color: p.lowlight,
                        borderRadius: BorderRadius.circular(12),
                        border: Border.all(color: p.border),
                      ),
                      child: Text(
                        'Belum ada lokasi tersimpan. Pilih titik di peta lalu ketuk Simpan.',
                        style: TextStyle(color: p.muted, fontSize: 13),
                      ),
                    )
                  else
                    Column(
                      children: core.savedLocations.map((loc) {
                        final isCurrent =
                            (loc.lat - core.mockLat).abs() < 1e-5 &&
                                (loc.lng - core.mockLng).abs() < 1e-5;
                        return Container(
                          margin: const EdgeInsets.only(bottom: 8),
                          decoration: BoxDecoration(
                            color: isCurrent
                                ? Pal.pop.withValues(alpha: 0.09)
                                : p.lowlight,
                            borderRadius: BorderRadius.circular(12),
                            border: Border.all(
                              color: isCurrent ? Pal.pop : p.border,
                              width: isCurrent ? 1.4 : 1,
                            ),
                          ),
                          child: InkWell(
                            borderRadius: BorderRadius.circular(12),
                            onTap: () => _moveTo(
                              core,
                              loc.lat,
                              loc.lng,
                              zoom: 17,
                              placeName: loc.name,
                            ),
                            child: Padding(
                              padding:
                                  const EdgeInsets.fromLTRB(12, 10, 6, 10),
                              child: Row(children: [
                                Container(
                                  width: 34,
                                  height: 34,
                                  decoration: BoxDecoration(
                                    color: p.surface,
                                    borderRadius: BorderRadius.circular(9),
                                    border: Border.all(
                                        color: isCurrent ? Pal.pop : p.border),
                                  ),
                                  child: Icon(
                                    isCurrent
                                        ? Icons.star_rounded
                                        : Icons.location_on_outlined,
                                    size: 18,
                                    color: isCurrent ? Pal.pop : p.muted,
                                  ),
                                ),
                                const SizedBox(width: 10),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        loc.name,
                                        style: TextStyle(
                                          color: p.text,
                                          fontWeight: FontWeight.w700,
                                          fontSize: 13.5,
                                        ),
                                      ),
                                      const SizedBox(height: 2),
                                      Text(
                                        '${loc.lat.toStringAsFixed(6)}, ${loc.lng.toStringAsFixed(6)}',
                                        style: mono.copyWith(
                                            color: p.muted, fontSize: 11.5),
                                      ),
                                    ],
                                  ),
                                ),
                                if (isCurrent)
                                  Container(
                                    padding: const EdgeInsets.symmetric(
                                        horizontal: 8, vertical: 4),
                                    decoration: BoxDecoration(
                                      color: Pal.green.withValues(alpha: 0.18),
                                      borderRadius: BorderRadius.circular(8),
                                    ),
                                    child: const Text(
                                      'Dipilih',
                                      style: TextStyle(
                                        color: Pal.green,
                                        fontSize: 11,
                                        fontWeight: FontWeight.w800,
                                      ),
                                    ),
                                  ),
                                IconButton(
                                  icon: Icon(Icons.delete_outline,
                                      size: 18, color: p.muted),
                                  tooltip: 'Hapus',
                                  visualDensity: VisualDensity.compact,
                                  onPressed: () =>
                                      core.deleteLocationPreset(loc.id),
                                ),
                              ]),
                            ),
                          ),
                        );
                      }).toList(),
                    ),

                  const SizedBox(height: 16),

                  // Behavior Toggles
                  const SectionLabel('PERILAKU MOCK GPS'),
                  const SizedBox(height: 8),
                  Container(
                    decoration: BoxDecoration(
                      color: p.lowlight,
                      borderRadius: BorderRadius.circular(12),
                      border: Border.all(color: p.border),
                    ),
                    child: Column(children: [
                      Padding(
                        padding: const EdgeInsets.fromLTRB(14, 10, 10, 10),
                        child: Row(children: [
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                    'Random micro-jitter (±${core.mockJitterMeters.toStringAsFixed(1)} m)',
                                    style: TextStyle(
                                        color: p.text,
                                        fontWeight: FontWeight.w700)),
                                const SizedBox(height: 2),
                                Text(
                                  'Geser koordinat & altitude tipis tiap update agar realistis.',
                                  style:
                                      TextStyle(color: p.muted, fontSize: 12),
                                ),
                              ],
                            ),
                          ),
                          Switch(
                            value: core.mockJitterEnabled,
                            activeThumbColor: Pal.pop,
                            onChanged: (v) =>
                                core.setMockOptions(jitterEnabled: v),
                          ),
                        ]),
                      ),
                      Divider(height: 1, color: p.border),
                      Padding(
                        padding: const EdgeInsets.fromLTRB(14, 10, 10, 10),
                        child: Row(children: [
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text('Mock GPS + Network + Fused',
                                    style: TextStyle(
                                        color: p.text,
                                        fontWeight: FontWeight.w700)),
                                const SizedBox(height: 2),
                                Text(
                                  'Suntik ke semua provider lokasi Android agar konsisten.',
                                  style:
                                      TextStyle(color: p.muted, fontSize: 12),
                                ),
                              ],
                            ),
                          ),
                          Switch(
                            value: core.mockAllProviders,
                            activeThumbColor: Pal.pop,
                            onChanged: (v) =>
                                core.setMockOptions(allProviders: v),
                          ),
                        ]),
                      ),
                    ]),
                  ),
                ],
              ),
            );
          },
        ),
      ],
    );
  }
}

class _SearchResult {
  final String label;
  final double lat;
  final double lng;
  const _SearchResult(
      {required this.label, required this.lat, required this.lng});
}

class _StatusPill extends StatelessWidget {
  final bool running;
  final String? label;
  const _StatusPill({required this.running, this.label});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final color = running ? Pal.green : p.muted;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 5),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.16),
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: color.withValues(alpha: 0.5)),
      ),
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        Container(
          width: 6,
          height: 6,
          decoration: BoxDecoration(color: color, shape: BoxShape.circle),
        ),
        const SizedBox(width: 5),
        Text(
          label ?? (running ? 'ACTIVE' : 'OFF'),
          style: TextStyle(
            color: color,
            fontSize: 10.5,
            fontWeight: FontWeight.w800,
            letterSpacing: 0.6,
          ),
        ),
      ]),
    );
  }
}

class _FloatingMapBtn extends StatelessWidget {
  final IconData icon;
  final String tooltip;
  final VoidCallback onTap;
  final bool active;
  final bool loading;
  const _FloatingMapBtn({
    required this.icon,
    required this.tooltip,
    required this.onTap,
    this.active = false,
    this.loading = false,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return Material(
      color: active ? Pal.pop : p.surface.withValues(alpha: 0.95),
      borderRadius: BorderRadius.circular(12),
      elevation: 4,
      shadowColor: Colors.black54,
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(12),
        child: Tooltip(
          message: tooltip,
          child: Container(
            width: 40,
            height: 40,
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(12),
              border: Border.all(color: active ? Pal.pop : p.border),
            ),
            child: loading
                ? Center(
                    child: SizedBox(
                      width: 16,
                      height: 16,
                      child: CircularProgressIndicator(
                        strokeWidth: 2,
                        color: active ? Colors.white : p.text,
                      ),
                    ),
                  )
                : Icon(
                    icon,
                    size: 19,
                    color: active ? Colors.white : p.text,
                  ),
          ),
        ),
      ),
    );
  }
}

class _LayerChip extends StatelessWidget {
  final String label;
  final bool selected;
  final VoidCallback onTap;
  const _LayerChip(
      {required this.label, required this.selected, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(7),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 6),
        decoration: BoxDecoration(
          color: selected ? Pal.pop : Colors.transparent,
          borderRadius: BorderRadius.circular(7),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: selected ? Colors.white : p.text,
            fontSize: 11.5,
            fontWeight: FontWeight.w700,
          ),
        ),
      ),
    );
  }
}

class _ModePill extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback onTap;
  const _ModePill({
    required this.icon,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return Expanded(
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(20),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
          decoration: BoxDecoration(
            color: selected ? Pal.blue : p.lowlight,
            borderRadius: BorderRadius.circular(20),
            border: Border.all(color: selected ? Pal.blue : p.border),
          ),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(
                icon,
                size: 14,
                color: selected ? Colors.white : p.muted,
              ),
              const SizedBox(width: 5),
              Flexible(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: selected ? Colors.white : p.text,
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _StepperBtn extends StatelessWidget {
  final String label;
  final VoidCallback onTap;
  const _StepperBtn({required this.label, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(8),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
        decoration: BoxDecoration(
          color: p.lowlight,
          borderRadius: BorderRadius.circular(8),
          border: Border.all(color: p.border),
        ),
        child: Text(
          label,
          style: mono.copyWith(
            color: p.text,
            fontSize: 12,
            fontWeight: FontWeight.w800,
          ),
        ),
      ),
    );
  }
}

class _InfoMetric extends StatelessWidget {
  final String label;
  final String value;
  final VoidCallback onTap;
  const _InfoMetric({
    required this.label,
    required this.value,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(8),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 2, horizontal: 4),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(label, style: TextStyle(color: p.muted, fontSize: 10.5)),
            const SizedBox(height: 1),
            Text(
              value,
              style: mono.copyWith(
                color: p.text,
                fontSize: 12.5,
                fontWeight: FontWeight.w700,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
