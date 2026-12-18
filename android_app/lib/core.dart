import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'gemini_rules.dart';
import 'rules.dart';

/// One row of the traffic list (pollEvents item, see CONTRACT.md).
class ExSummary {
  final int id;
  final int ts;
  final String method, scheme, host, path, state;
  final int port;
  final int? status, durationMs;
  final int reqBytes, respBytes;
  final String? mime, error, app;
  final bool tlsFailed;

  ExSummary.fromJson(Map<String, dynamic> j)
      : id = (j['id'] as num).toInt(),
        ts = (j['ts'] as num?)?.toInt() ?? 0,
        method = (j['method'] ?? '') as String,
        scheme = (j['scheme'] ?? 'http') as String,
        host = (j['host'] ?? '') as String,
        port = (j['port'] as num?)?.toInt() ?? 0,
        path = (j['path'] ?? '') as String,
        status = (j['status'] as num?)?.toInt(),
        durationMs = (j['durationMs'] as num?)?.toInt(),
        reqBytes = (j['reqBytes'] as num?)?.toInt() ?? 0,
        respBytes = (j['respBytes'] as num?)?.toInt() ?? 0,
        mime = j['mime'] as String?,
        app = j['app'] as String?,
        state = (j['state'] ?? 'done') as String,
        error = j['error'] as String?,
        tlsFailed = (j['tlsFailed'] ?? false) as bool;

  String get url => '$scheme://$host$path';

  /// True only when TLS handshake failed before any HTTP request was read.
  bool get isTlsFailure => tlsFailed || state == 'tls_failed';

  /// Client gave up before the server answered (HTTP Toolkit's ⦸ rows).
  bool get aborted =>
      state == 'error' && (error ?? '').startsWith('Aborted');

  /// Closed or timed out by a Modify rule (e.g. "Close connection").
  bool get closedByRule =>
      state == 'error' &&
      !isTlsFailure &&
      ((error ?? '').contains('on purpose by a') ||
          (error ?? '').toLowerCase().contains('mock rule') ||
          (error ?? '').toLowerCase().contains('modify rule'));

  /// Any non-TLS request-level error (aborted, closed by rule, upstream error).
  bool get requestError => state == 'error' && !isTlsFailure;

  /// Kept for TLS failure counters & TLS notice cards.
  bool get failed => isTlsFailure;
}

class AppInfo {
  final String pkg, label;
  final Uint8List? icon;
  AppInfo(this.pkg, this.label, this.icon);
}

const bpkpPackage = 'id.go.bpkp.maphybrid';

class SavedLocation {
  final String id;
  final String name;
  final double lat;
  final double lng;
  const SavedLocation({
    required this.id,
    required this.name,
    required this.lat,
    required this.lng,
  });

  factory SavedLocation.fromJson(Map<String, dynamic> j) => SavedLocation(
        id: (j['id'] ?? '').toString(),
        name: (j['name'] ?? 'Saved').toString(),
        lat: (j['lat'] as num).toDouble(),
        lng: (j['lng'] as num).toDouble(),
      );

  Map<String, dynamic> toJson() => {
        'id': id,
        'name': name,
        'lat': lat,
        'lng': lng,
      };
}

class Stats {
  final bool running, tun;
  final int port, count, bytesUp, bytesDown, passthroughVersion;
  const Stats(
      {this.running = false,
      this.tun = false,
      this.port = 8000,
      this.count = 0,
      this.bytesUp = 0,
      this.bytesDown = 0,
      this.passthroughVersion = 0});
  factory Stats.fromJson(Map<String, dynamic> j) => Stats(
        running: (j['running'] ?? false) as bool,
        tun: (j['tun'] ?? false) as bool,
        port: (j['port'] as num?)?.toInt() ?? 8000,
        count: (j['count'] as num?)?.toInt() ?? 0,
        bytesUp: (j['bytesUp'] as num?)?.toInt() ?? 0,
        bytesDown: (j['bytesDown'] as num?)?.toInt() ?? 0,
        passthroughVersion: (j['passthroughVersion'] as num?)?.toInt() ?? 0,
      );
}

/// Owns all talk with the Kotlin side and the traffic list state.
class Core extends ChangeNotifier {
  static const _ch = MethodChannel('reqscope/core');
  static const _vpnEvents = EventChannel('reqscope/vpn_state');
  static const _mockLocEvents = EventChannel('reqscope/mock_location_state');

  final List<ExSummary> exchanges = [];
  int _sinceId = 0;
  String vpnState = 'disconnected';
  Stats stats = const Stats();
  String? lastError;
  bool nativeReady = false;
  bool darkTheme = true;
  int proxyPort = 8000;
  String rulesJson = '';
  List<RuleModel> rules = [];
  String filter = '';
  bool paused = false;

  /// false = only [selectedApps] go through the VPN.
  bool allApps = false;
  Set<String> selectedApps = {bpkpPackage};
  List<AppInfo>? installedApps;

  /// Default OFF: when enabled, hosts that fail TLS handshake (reject CA / pinning)
  /// are automatically added to [passthroughHosts] so subsequent connections bypass MITM.
  bool autoPassthroughTls = false;
  List<String> passthroughHosts = [];
  int _lastPassthroughVer = -1;

  // Gemini AI assistant settings
  String geminiApiKey = '';
  String geminiModel = 'gemini-3.5-flash-lite';
  List<String> geminiModels = List<String>.from(kGeminiModels);
  bool syncingGeminiModels = false;
  String? geminiModelsError;

  // Mock Location state
  String mockLocState = 'stopped';
  bool hasLocationPermission = false;
  bool isMockAppSelected = false;
  double mockLat = -6.191240;
  double mockLng = 106.872110;
  double mockAltitude = 15.0;
  String mockAltitudeMode = 'auto'; // auto | real | manual
  double? autoElevation;
  double? realGpsAltitude;
  String? realGpsProvider;
  double manualAltitude = 15.0;
  bool fetchingElevation = false;
  String? elevationError;
  int _elevReqSeq = 0;
  double mockAccuracy = 5.0;
  double mockJitterMeters = 2.0;
  bool mockJitterEnabled = true;
  int mockIntervalMs = 1000;
  bool mockAllProviders = true;
  String mapLayer = 'road'; // road | satellite | hybrid
  List<SavedLocation> savedLocations = [];
  String? mockLocError;

  // Proxy-level API Location Override (works WITHOUT Android Developer Mode mock location)
  bool apiLocEnabled = false;
  bool apiLocOverrideAltitude = true;
  bool apiLocOverrideAccuracy = true;
  bool apiLocOverrideAddress = true;
  String apiLocPoi = '';
  String apiLocPlace = '';
  String apiLocPoiMode = 'auto'; // auto | place | district | city
  String apiLocCity = '';
  String apiLocProvince = '';
  String apiLocAddress = '';
  String apiLocSource = '';
  List<String> apiLocHosts = [];
  bool fetchingAddress = false;
  int _geoReqSeq = 0;
  String _pendingPlaceHint = '';

  bool get mockLocRunning => mockLocState == 'running';
  bool get anyLocationMockActive => apiLocEnabled || mockLocRunning;

  String get altitudeSourceLabel => switch (mockAltitudeMode) {
        'real' => 'GPS Asli',
        'manual' => 'Manual',
        _ => 'Otomatis',
      };

  String get altitudeDetailText => switch (mockAltitudeMode) {
        'real' => realGpsAltitude != null
            ? 'Mengikuti sensor GPS perangkat (${realGpsProvider ?? 'gps'})'
            : 'Belum ada data altitude dari GPS perangkat',
        'manual' => 'Nilai ketinggian diatur manual',
        _ => fetchingElevation
            ? 'Mengambil elevasi permukaan tanah…'
            : (autoElevation != null
                ? 'Elevasi permukaan tanah titik pin'
                : (elevationError ?? 'Menggunakan fallback 15.0 m')),
      };

  Timer? _poll;
  String? _lastStatsRaw;
  StreamSubscription? _vpnSub;
  StreamSubscription? _mockLocSub;

  Future<void> boot() async {
    final p = await SharedPreferences.getInstance();
    darkTheme = p.getBool('dark') ?? true;
    proxyPort = p.getInt('port') ?? 8000;
    rulesJson = p.getString('rules') ?? '';
    rules = RuleModel.parseJson(rulesJson);
    allApps = p.getBool('allApps') ?? false;
    selectedApps = (p.getStringList('apps') ?? [bpkpPackage]).toSet();
    autoPassthroughTls = p.getBool('autoPassthroughTls') ?? false;
    passthroughHosts = List<String>.from(p.getStringList('passthroughHosts') ?? const []);
    geminiApiKey = p.getString('geminiApiKey') ?? '';
    geminiModel = p.getString('geminiModel') ?? 'gemini-3.5-flash-lite';
    final cachedModels = p.getStringList('geminiModels');
    if (cachedModels != null && cachedModels.isNotEmpty) {
      geminiModels = cachedModels;
    }
    mockLat = p.getDouble('mockLat') ?? -6.191240;
    mockLng = p.getDouble('mockLng') ?? 106.872110;
    mockAltitudeMode = p.getString('mockAltitudeMode') ?? 'auto';
    manualAltitude = p.getDouble('manualAltitude') ?? 15.0;
    mockAltitude = p.getDouble('mockAltitude') ?? manualAltitude;
    mockAccuracy = p.getDouble('mockAccuracy') ?? 5.0;
    mockJitterMeters = p.getDouble('mockJitterMeters') ?? 2.0;
    mockJitterEnabled = p.getBool('mockJitterEnabled') ?? true;
    mockIntervalMs = p.getInt('mockIntervalMs') ?? 1000;
    mockAllProviders = p.getBool('mockAllProviders') ?? true;
    mapLayer = p.getString('mapLayer') ?? 'road';
    apiLocEnabled = p.getBool('apiLocEnabled') ?? false;
    apiLocOverrideAltitude = p.getBool('apiLocOverrideAltitude') ?? true;
    apiLocOverrideAccuracy = p.getBool('apiLocOverrideAccuracy') ?? true;
    apiLocOverrideAddress = p.getBool('apiLocOverrideAddress') ?? true;
    apiLocPoi = p.getString('apiLocPoi') ?? '';
    apiLocPlace = p.getString('apiLocPlace') ?? '';
    apiLocPoiMode = p.getString('apiLocPoiMode') ?? 'auto';
    apiLocCity = p.getString('apiLocCity') ?? '';
    apiLocProvince = p.getString('apiLocProvince') ?? '';
    apiLocAddress = p.getString('apiLocAddress') ?? '';
    apiLocSource = p.getString('apiLocSource') ?? '';
    apiLocHosts = List<String>.from(p.getStringList('apiLocHosts') ?? const []);
    final rawSaved = p.getString('savedLocations');
    if (rawSaved != null && rawSaved.isNotEmpty) {
      try {
        final list = jsonDecode(rawSaved) as List;
        savedLocations = list
            .whereType<Map>()
            .map((m) => SavedLocation.fromJson(Map<String, dynamic>.from(m)))
            .toList();
      } catch (_) {
        savedLocations = [];
      }
    } else {
      savedLocations = const [
        SavedLocation(
            id: 'preset_bpkp',
            name: 'BPKP Pusat (Pramuka)',
            lat: -6.191240,
            lng: 106.872110),
      ];
    }
    notifyListeners();

    try {
      await _ch.invokeMethod('init');
      nativeReady = true;
      await _ch.invokeMethod('startProxy', {'port': proxyPort});
      await _pushPassthroughToCore();
      await _pushLocationOverrideToCore();
      if (rulesJson.isNotEmpty) {
        await _ch.invokeMethod('setRules', {'json': rulesJson});
        await _syncRulesFromCore();
      }
      vpnState = (await _ch.invokeMethod<String>('vpnState')) ?? vpnState;
      await refreshMockLocationStatus();
    } on MissingPluginException {
      lastError = 'Native bridge missing (debug UI only).';
    } on PlatformException catch (e) {
      lastError = e.message ?? e.code;
    }
    _vpnSub = _vpnEvents.receiveBroadcastStream().listen((e) {
      final prev = vpnState;
      vpnState = e.toString();
      if (vpnState.startsWith('error:')) {
        lastError = vpnState.substring(6);
      }
      // Core.stop() tears down the explicit proxy too; bring it back.
      if (nativeReady && prev != vpnState && vpnState == 'disconnected') {
        _ch.invokeMethod('startProxy', {'port': proxyPort}).catchError((_) {});
      }
      notifyListeners();
    }, onError: (_) {});
    _mockLocSub = _mockLocEvents.receiveBroadcastStream().listen((e) {
      final s = e.toString();
      mockLocState = s;
      if (s.startsWith('error:')) {
        mockLocError = s.substring(6);
      } else if (s == 'running') {
        mockLocError = null;
      }
      notifyListeners();
    }, onError: (_) {});
    _poll = Timer.periodic(const Duration(milliseconds: 500), (_) => _tick());
    notifyListeners();
  }

  Future<void> _tick() async {
    if (!nativeReady) return;
    try {
      var changed = false;
      final s = await _ch.invokeMethod<String>('stats');
      if (s != null && s != _lastStatsRaw) {
        _lastStatsRaw = s;
        stats = Stats.fromJson(jsonDecode(s));
        if (stats.passthroughVersion != _lastPassthroughVer) {
          _lastPassthroughVer = stats.passthroughVersion;
          await _syncPassthroughFromCore();
        }
        changed = true;
      }
      if (!paused) {
        final raw =
            await _ch.invokeMethod<String>('pollEvents', {'sinceId': _sinceId});
        if (raw != null && raw.isNotEmpty) {
          final list = jsonDecode(raw);
          if (list is List && list.isNotEmpty) {
            changed = true;
            for (final j in list) {
              final ex = ExSummary.fromJson(Map<String, dynamic>.from(j));
              final i = exchanges.indexWhere((e) => e.id == ex.id);
              if (i >= 0) {
                exchanges[i] = ex;
              } else {
                exchanges.add(ex);
              }
            }
            _advanceCursor();
            if (exchanges.length > 5000) {
              exchanges.removeRange(0, exchanges.length - 5000);
            }
          }
        }
      }
      if (changed) notifyListeners();
    } catch (e) {
      if (kDebugMode) debugPrint('poll: $e');
    }
  }

  /// Re-poll from the oldest still-pending exchange so it gets its final state.
  /// Exchanges pending for over 60s (long polls, websockets) stop holding it back.
  void _advanceCursor() {
    if (exchanges.isEmpty) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    int? oldestPending;
    var maxId = _sinceId;
    for (final e in exchanges) {
      if (e.id > maxId) maxId = e.id;
      if (e.state == 'pending' &&
          (e.ts == 0 || now - e.ts < 60000) &&
          (oldestPending == null || e.id < oldestPending)) {
        oldestPending = e.id;
      }
    }
    _sinceId = oldestPending != null ? oldestPending - 1 : maxId;
  }

  List<ExSummary> get visible {
    if (filter.isEmpty) return exchanges;
    final f = filter.toLowerCase();
    return exchanges
        .where((e) =>
            e.url.toLowerCase().contains(f) ||
            e.method.toLowerCase() == f ||
            '${e.status ?? ''}'.startsWith(f))
        .toList();
  }

  bool get vpnOn => vpnState == 'connected';
  bool get vpnBusy => vpnState == 'connecting';

  Future<void> toggleVpn() async {
    lastError = null;
    try {
      if (vpnOn || vpnBusy) {
        await _ch.invokeMethod('stopVpn');
      } else {
        vpnState = 'connecting';
        notifyListeners();
        final ok = await _ch.invokeMethod<bool>('startVpn', {
              'apps': allApps || selectedApps.isEmpty
                  ? null
                  : selectedApps.toList(),
            }) ??
            false;
        if (!ok) vpnState = 'disconnected';
      }
    } on PlatformException catch (e) {
      lastError = e.message ?? e.code;
      vpnState = 'disconnected';
    } on MissingPluginException {
      lastError = 'Native bridge missing.';
      vpnState = 'disconnected';
    }
    notifyListeners();
  }

  bool _loadingApps = false;

  Future<void> loadApps() async {
    if (installedApps != null || _loadingApps) return;
    _loadingApps = true;
    try {
      List<dynamic> raw;
      try {
        raw = await _ch.invokeMethod<List>('listApps') ?? [];
      } catch (_) {
        await Future.delayed(const Duration(milliseconds: 300));
        raw = await _ch.invokeMethod<List>('listApps') ?? [];
      }
      installedApps = raw.map((e) {
        final m = Map<String, dynamic>.from(e as Map);
        final icon = m['icon'];
        return AppInfo(m['package'] as String, m['label'] as String,
            icon is Uint8List && icon.isNotEmpty ? icon : null);
      }).toList();
    } catch (e) {
      installedApps = [];
      lastError = 'Could not list apps: $e';
    } finally {
      _loadingApps = false;
    }
    notifyListeners();
  }

  AppInfo? appInfo(String pkg) {
    for (final a in installedApps ?? const <AppInfo>[]) {
      if (a.pkg == pkg) return a;
    }
    return null;
  }

  Future<void> setScope({bool? all, Set<String>? apps}) async {
    if (all != null) allApps = all;
    if (apps != null) selectedApps = apps;
    final p = await SharedPreferences.getInstance();
    await p.setBool('allApps', allApps);
    await p.setStringList('apps', selectedApps.toList());
    notifyListeners();
    // VPN app lists are fixed at establish(); restart to apply.
    if (vpnOn) {
      await _ch.invokeMethod('stopVpn').catchError((_) {});
      await Future.delayed(const Duration(milliseconds: 600));
      vpnState = 'disconnected';
      await toggleVpn();
    }
  }

  Future<String?> installCa() async {
    try {
      return await _ch.invokeMethod<String>('installCa');
    } on PlatformException catch (e) {
      lastError = e.message;
      notifyListeners();
      return null;
    }
  }

  Future<String?> caPem() async {
    try {
      return await _ch.invokeMethod<String>('caCertPem');
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> getExchange(int id) async {
    try {
      final raw = await _ch.invokeMethod<String>('getExchange', {'id': id});
      if (raw == null) return null;
      return Map<String, dynamic>.from(jsonDecode(raw));
    } catch (e) {
      return {'error': '$e'};
    }
  }

  Future<void> _syncRulesFromCore() async {
    try {
      final raw = await _ch.invokeMethod<String>('getRules');
      if (raw != null && raw.trim().startsWith('[')) {
        rules = RuleModel.parseJson(raw);
        rulesJson = RuleModel.encodeList(rules);
        return;
      }
    } catch (_) {}
    rules = RuleModel.parseJson(rulesJson);
  }

  Future<String?> setRules(String json) async {
    try {
      jsonDecode(json); // validate before crossing FFI
    } catch (e) {
      return 'Invalid JSON: $e';
    }
    try {
      final r = await _ch.invokeMethod('setRules', {'json': json});
      if (r is int && r != 0) {
        return 'Not a valid .htkrules file (the core could not parse its rules)';
      }
    } on PlatformException catch (e) {
      return e.message ?? e.code;
    } on MissingPluginException {
      return 'Native bridge missing.';
    }
    rulesJson = json;
    await _syncRulesFromCore();
    (await SharedPreferences.getInstance()).setString('rules', rulesJson);
    notifyListeners();
    return null;
  }

  Future<String?> saveRules(List<RuleModel> next) async {
    for (var i = 0; i < next.length; i++) {
      next[i].id = i + 1;
    }
    final encoded = RuleModel.encodeList(next);
    final err = await setRules(encoded);
    if (err == null) {
      rules = next.map((r) => r.copy()).toList();
      notifyListeners();
    }
    return err;
  }

  Future<String?> toggleRule(int index, bool enabled) async {
    if (index < 0 || index >= rules.length) return null;
    final next = rules.map((r) => r.copy()).toList();
    next[index].enabled = enabled;
    return saveRules(next);
  }

  /// Opens the system file picker and applies the chosen .htkrules file.
  /// Returns null when cancelled, otherwise (fileName, errorOrNull).
  Future<(String, String?)?> importRulesFile() async {
    Map? picked;
    try {
      picked = await _ch.invokeMethod<Map>('pickRulesFile');
    } on PlatformException catch (e) {
      return ('', e.message ?? e.code);
    } on MissingPluginException {
      return ('', 'Native bridge missing.');
    }
    if (picked == null) return null;
    final name = (picked['name'] ?? 'rules') as String;
    final text = ((picked['text'] ?? '') as String).replaceFirst('\uFEFF', '');
    if (text.trim().isEmpty) return (name, 'File is empty');
    final err = await setRules(text.trim());
    return (name, err);
  }

  /// Exports current [rules] as an HTTP Toolkit `.htkrules` file via system save picker.
  /// Returns null when cancelled, otherwise (savedNameOrPath, errorOrNull).
  Future<(String, String?)?> exportRulesFile({String? fileName}) async {
    final content = RuleModel.encodeHtkRules(rules);
    final now = DateTime.now();
    final defaultName = fileName ??
        'we-http-rules-${now.year}${now.month.toString().padLeft(2, '0')}${now.day.toString().padLeft(2, '0')}.htkrules';
    try {
      final saved = await _ch.invokeMethod<String>('exportRulesFile', {
        'content': content,
        'fileName': defaultName,
      });
      if (saved == null) return null;
      return (saved, null);
    } on PlatformException catch (e) {
      return ('', e.message ?? e.code);
    } on MissingPluginException {
      return ('', 'Native bridge missing.');
    }
  }

  Future<void> setGeminiConfig({String? apiKey, String? model}) async {
    final p = await SharedPreferences.getInstance();
    var keyChanged = false;
    if (apiKey != null) {
      final cleaned = apiKey.trim();
      keyChanged = cleaned != geminiApiKey;
      geminiApiKey = cleaned;
      await p.setString('geminiApiKey', geminiApiKey);
      if (geminiApiKey.isEmpty) {
        geminiModels = List<String>.from(kGeminiModels);
        geminiModelsError = null;
        await p.remove('geminiModels');
      }
    }
    if (model != null && model.trim().isNotEmpty) {
      geminiModel = model.trim();
      await p.setString('geminiModel', geminiModel);
    }
    notifyListeners();
    if (keyChanged && geminiApiKey.isNotEmpty) {
      unawaited(syncGeminiModels());
    }
  }

  Future<String?> syncGeminiModels() async {
    if (geminiApiKey.trim().isEmpty) {
      geminiModelsError = 'API Key belum diisi';
      notifyListeners();
      return geminiModelsError;
    }
    syncingGeminiModels = true;
    geminiModelsError = null;
    notifyListeners();
    try {
      final fetched = await GeminiRuleClient.fetchModels(geminiApiKey);
      if (fetched.isNotEmpty) {
        geminiModels = fetched;
        final p = await SharedPreferences.getInstance();
        await p.setStringList('geminiModels', geminiModels);
        if (!geminiModels.contains(geminiModel) ||
            geminiModel.startsWith('gemini-2.')) {
          geminiModel = geminiModels.firstWhere(
            (m) => m == 'gemini-3.5-flash-lite',
            orElse: () => geminiModels.firstWhere(
              (m) => m.contains('flash-lite') && !m.startsWith('gemini-2.'),
              orElse: () => geminiModels.first,
            ),
          );
          await p.setString('geminiModel', geminiModel);
        }
      }
      return null;
    } catch (e) {
      geminiModelsError = '$e'.replaceFirst('Exception: ', '');
      return geminiModelsError;
    } finally {
      syncingGeminiModels = false;
      notifyListeners();
    }
  }

  Future<void> clear() async {
    exchanges.clear();
    try {
      await _ch.invokeMethod('clear');
    } catch (_) {}
    notifyListeners();
  }

  void setFilter(String f) {
    filter = f;
    notifyListeners();
  }

  void togglePause() {
    paused = !paused;
    notifyListeners();
  }

  Future<void> setDark(bool v) async {
    darkTheme = v;
    notifyListeners();
    (await SharedPreferences.getInstance()).setBool('dark', v);
  }

  Future<void> setPort(int port) async {
    proxyPort = port;
    (await SharedPreferences.getInstance()).setInt('port', port);
    try {
      await _ch.invokeMethod('startProxy', {'port': port});
    } catch (_) {}
    notifyListeners();
  }

  static String _normHost(String h) =>
      h.trim().replaceAll(RegExp(r'\.+$'), '').toLowerCase();

  bool isPassthroughHost(String host) {
    final h = _normHost(host);
    if (h.isEmpty) return false;
    for (final pat in passthroughHosts) {
      if (pat == h) return true;
      if (pat.startsWith('*.')) {
        final suffix = pat.substring(2);
        if (h == suffix || h.endsWith('.$suffix')) return true;
      }
    }
    return false;
  }

  Future<void> _pushPassthroughToCore() async {
    if (!nativeReady) return;
    try {
      final payload = jsonEncode({
        'autoTlsFailed': autoPassthroughTls,
        'hosts': passthroughHosts,
      });
      await _ch.invokeMethod('setPassthrough', {'json': payload});
    } catch (_) {}
  }

  Future<void> _syncPassthroughFromCore() async {
    if (!nativeReady) return;
    try {
      final raw = await _ch.invokeMethod<String>('getPassthrough');
      if (raw == null || raw.isEmpty) return;
      final j = jsonDecode(raw);
      if (j is! Map) return;
      final nextAuto = (j['autoTlsFailed'] ?? autoPassthroughTls) as bool;
      final nextHosts = (j['hosts'] is List)
          ? (j['hosts'] as List).map((e) => e.toString()).toList()
          : passthroughHosts;
      if (nextAuto != autoPassthroughTls ||
          nextHosts.length != passthroughHosts.length ||
          !listEquals(nextHosts, passthroughHosts)) {
        autoPassthroughTls = nextAuto;
        passthroughHosts = nextHosts;
        final p = await SharedPreferences.getInstance();
        await p.setBool('autoPassthroughTls', autoPassthroughTls);
        await p.setStringList('passthroughHosts', passthroughHosts);
      }
    } catch (_) {}
  }

  Future<void> setAutoPassthroughTls(bool v) async {
    autoPassthroughTls = v;
    notifyListeners();
    (await SharedPreferences.getInstance()).setBool('autoPassthroughTls', v);
    await _pushPassthroughToCore();
  }

  Future<void> addPassthroughHost(String host) async {
    final h = _normHost(host);
    if (h.isEmpty || h == 'unknown') return;
    if (!passthroughHosts.contains(h)) {
      passthroughHosts = [...passthroughHosts, h]..sort();
      notifyListeners();
      (await SharedPreferences.getInstance())
          .setStringList('passthroughHosts', passthroughHosts);
      await _pushPassthroughToCore();
    }
  }

  Future<void> removePassthroughHost(String host) async {
    final h = _normHost(host);
    final next = passthroughHosts.where((x) => x != h).toList();
    if (next.length != passthroughHosts.length) {
      passthroughHosts = next;
      notifyListeners();
      (await SharedPreferences.getInstance())
          .setStringList('passthroughHosts', passthroughHosts);
      await _pushPassthroughToCore();
    }
  }

  Future<void> clearPassthroughHosts() async {
    if (passthroughHosts.isEmpty) return;
    passthroughHosts = [];
    notifyListeners();
    (await SharedPreferences.getInstance())
        .setStringList('passthroughHosts', passthroughHosts);
    await _pushPassthroughToCore();
  }

  Future<void> refreshMockLocationStatus() async {
    try {
      final raw = await _ch.invokeMethod<Map>('mockLocationStatus');
      if (raw != null) {
        final m = Map<String, dynamic>.from(raw);
        mockLocState = (m['state'] ?? mockLocState).toString();
        hasLocationPermission = (m['hasLocationPermission'] ?? false) as bool;
        isMockAppSelected = (m['isMockAppSelected'] ?? false) as bool;
        if (mockLocRunning) {
          final lat = (m['lat'] as num?)?.toDouble();
          final lng = (m['lng'] as num?)?.toDouble();
          if (lat != null && lng != null) {
            mockLat = lat;
            mockLng = lng;
          }
        }
        notifyListeners();
      }
    } catch (_) {}
  }

  Future<bool> requestLocationPermission() async {
    try {
      final ok = await _ch.invokeMethod<bool>('requestLocationPermission') ?? false;
      await refreshMockLocationStatus();
      return ok;
    } catch (_) {
      return false;
    }
  }

  Future<void> openDeveloperSettings() async {
    try {
      await _ch.invokeMethod('openDeveloperSettings');
    } catch (_) {}
  }

  Future<(double, double)?> getCurrentLocation({bool requestIfNeeded = true}) async {
    try {
      if (!hasLocationPermission) {
        if (!requestIfNeeded) return null;
        final ok = await requestLocationPermission();
        if (!ok) return null;
      }
      final raw = await _ch.invokeMethod<Map>('getCurrentLocation');
      if (raw == null) return null;
      final lat = (raw['lat'] as num?)?.toDouble();
      final lng = (raw['lng'] as num?)?.toDouble();
      final hasAlt = (raw['hasAltitude'] ?? false) as bool;
      final alt = (raw['altitude'] as num?)?.toDouble();
      if (hasAlt && alt != null) {
        realGpsAltitude = alt;
        realGpsProvider = (raw['provider'] ?? 'gps').toString();
        if (mockAltitudeMode == 'real') {
          await _applyEffectiveAltitude(alt);
        } else {
          notifyListeners();
        }
      }
      if (lat == null || lng == null) return null;
      return (lat, lng);
    } catch (_) {
      return null;
    }
  }

  Future<void> refreshRealGpsAltitude({bool requestIfNeeded = false}) async {
    await getCurrentLocation(requestIfNeeded: requestIfNeeded);
  }

  Future<void> fetchElevationForCurrentCoords() async {
    final seq = ++_elevReqSeq;
    final lat = mockLat;
    final lng = mockLng;
    fetchingElevation = true;
    elevationError = null;
    notifyListeners();
    try {
      final uri = Uri.https('api.open-meteo.com', '/v1/elevation', {
        'latitude': lat.toStringAsFixed(6),
        'longitude': lng.toStringAsFixed(6),
      });
      final client = HttpClient()..connectionTimeout = const Duration(seconds: 6);
      try {
        final req = await client.getUrl(uri);
        req.headers.set(HttpHeaders.userAgentHeader, 'WeHTTP-Android/1.0');
        final resp = await req.close().timeout(const Duration(seconds: 8));
        final body = await resp.transform(utf8.decoder).join();
        if (seq != _elevReqSeq) return;
        if (resp.statusCode == 200) {
          final j = jsonDecode(body);
          final list = (j is Map ? j['elevation'] : null);
          if (list is List && list.isNotEmpty && list.first is num) {
            final elev = (list.first as num).toDouble();
            autoElevation = elev;
            elevationError = null;
            if (mockAltitudeMode == 'auto') {
              await _applyEffectiveAltitude(elev);
            }
          }
        } else {
          elevationError = 'Elevasi tidak tersedia (HTTP ${resp.statusCode})';
        }
      } finally {
        client.close(force: true);
      }
    } catch (_) {
      if (seq != _elevReqSeq) return;
      elevationError = 'Offline — memakai nilai terakhir';
    } finally {
      if (seq == _elevReqSeq) {
        fetchingElevation = false;
        notifyListeners();
      }
    }
  }

  Future<void> _applyEffectiveAltitude(double alt) async {
    mockAltitude = alt.clamp(-500.0, 9000.0);
    notifyListeners();
    final p = await SharedPreferences.getInstance();
    await p.setDouble('mockAltitude', mockAltitude);
    if (mockLocRunning) {
      try {
        await _ch.invokeMethod('updateMockLocation', _mockLocationArgs());
      } catch (_) {}
    }
    if (apiLocEnabled) {
      await _pushLocationOverrideToCore();
    }
  }

  Future<void> setMockAltitudeMode(String mode) async {
    mockAltitudeMode = mode;
    notifyListeners();
    final p = await SharedPreferences.getInstance();
    await p.setString('mockAltitudeMode', mode);
    if (mode == 'auto') {
      if (autoElevation != null) {
        await _applyEffectiveAltitude(autoElevation!);
      }
      unawaited(fetchElevationForCurrentCoords());
    } else if (mode == 'real') {
      await refreshRealGpsAltitude(requestIfNeeded: true);
      if (realGpsAltitude != null) {
        await _applyEffectiveAltitude(realGpsAltitude!);
      }
    } else {
      await _applyEffectiveAltitude(manualAltitude);
    }
  }

  Future<void> setManualAltitude(double alt) async {
    manualAltitude = alt.clamp(-500.0, 9000.0);
    final p = await SharedPreferences.getInstance();
    await p.setDouble('manualAltitude', manualAltitude);
    if (mockAltitudeMode == 'manual') {
      await _applyEffectiveAltitude(manualAltitude);
    } else {
      notifyListeners();
    }
  }

  Map<String, dynamic> _mockLocationArgs() => {
        'lat': mockLat,
        'lng': mockLng,
        'altitude': mockAltitude,
        'accuracy': mockAccuracy,
        'jitter': mockJitterEnabled ? mockJitterMeters : 0.0,
        'intervalMs': mockIntervalMs,
        'allProviders': mockAllProviders,
      };

  Future<void> setMockCoords(double lat, double lng, {String? placeName}) async {
    mockLat = lat.clamp(-90.0, 90.0);
    mockLng = lng.clamp(-180.0, 180.0);
    final hint = placeName?.trim() ?? '';
    _pendingPlaceHint = hint;
    if (hint.isNotEmpty) {
      apiLocPlace = hint;
    }
    notifyListeners();
    final p = await SharedPreferences.getInstance();
    await p.setDouble('mockLat', mockLat);
    await p.setDouble('mockLng', mockLng);
    if (hint.isNotEmpty) {
      await p.setString('apiLocPlace', apiLocPlace);
    }
    if (mockLocRunning) {
      try {
        await _ch.invokeMethod('updateMockLocation', _mockLocationArgs());
      } catch (_) {}
    }
    if (apiLocEnabled) {
      await _pushLocationOverrideToCore();
    }
    if (mockAltitudeMode == 'auto') {
      unawaited(fetchElevationForCurrentCoords());
    }
    if (apiLocOverrideAddress) {
      unawaited(fetchAddressForCurrentCoords());
    }
  }

  Future<void> setMockOptions({
    double? accuracy,
    double? jitterMeters,
    bool? jitterEnabled,
    int? intervalMs,
    bool? allProviders,
  }) async {
    if (accuracy != null) mockAccuracy = accuracy.clamp(1.0, 200.0);
    if (jitterMeters != null) mockJitterMeters = jitterMeters.clamp(0.0, 100.0);
    if (jitterEnabled != null) mockJitterEnabled = jitterEnabled;
    if (intervalMs != null) mockIntervalMs = intervalMs.clamp(250, 10000);
    if (allProviders != null) mockAllProviders = allProviders;
    notifyListeners();
    final p = await SharedPreferences.getInstance();
    await p.setDouble('mockAccuracy', mockAccuracy);
    await p.setDouble('mockJitterMeters', mockJitterMeters);
    await p.setBool('mockJitterEnabled', mockJitterEnabled);
    await p.setInt('mockIntervalMs', mockIntervalMs);
    await p.setBool('mockAllProviders', mockAllProviders);
    if (mockLocRunning) {
      try {
        await _ch.invokeMethod('updateMockLocation', _mockLocationArgs());
      } catch (_) {}
    }
    if (apiLocEnabled) {
      await _pushLocationOverrideToCore();
    }
  }

  Future<void> _pushLocationOverrideToCore() async {
    if (!nativeReady) return;
    try {
      final payload = jsonEncode({
        'enabled': apiLocEnabled,
        'lat': mockLat,
        'lng': mockLng,
        'altitude': mockAltitude,
        'override_altitude': apiLocOverrideAltitude,
        'override_accuracy': apiLocOverrideAccuracy,
        'accuracy': mockAccuracy,
        'override_address': apiLocOverrideAddress,
        'point_of_interest': apiLocPoi,
        'poi_place': apiLocPlace,
        'poi_mode': apiLocPoiMode,
        'city': apiLocCity,
        'province': apiLocProvince,
        'address': apiLocAddress,
        'hosts': apiLocHosts,
      });
      await _ch.invokeMethod('setLocationOverride', {'json': payload});
    } catch (_) {}
  }

  Future<void> setApiLocationEnabled(bool v) async {
    apiLocEnabled = v;
    notifyListeners();
    (await SharedPreferences.getInstance()).setBool('apiLocEnabled', v);
    await _pushLocationOverrideToCore();
    if (v && apiLocOverrideAddress && (apiLocCity.isEmpty || apiLocAddress.isEmpty)) {
      unawaited(fetchAddressForCurrentCoords());
    }
  }

  Future<void> setApiLocationOptions({
    bool? overrideAltitude,
    bool? overrideAccuracy,
    bool? overrideAddress,
    String? poi,
    String? place,
    String? poiMode,
    String? city,
    String? province,
    String? address,
    List<String>? hosts,
  }) async {
    final p = await SharedPreferences.getInstance();
    if (overrideAltitude != null) {
      apiLocOverrideAltitude = overrideAltitude;
      await p.setBool('apiLocOverrideAltitude', apiLocOverrideAltitude);
    }
    if (overrideAccuracy != null) {
      apiLocOverrideAccuracy = overrideAccuracy;
      await p.setBool('apiLocOverrideAccuracy', apiLocOverrideAccuracy);
    }
    if (overrideAddress != null) {
      apiLocOverrideAddress = overrideAddress;
      await p.setBool('apiLocOverrideAddress', apiLocOverrideAddress);
    }
    if (poiMode != null) {
      apiLocPoiMode = poiMode;
      await p.setString('apiLocPoiMode', apiLocPoiMode);
    }
    var editedAddr = false;
    if (poi != null) {
      apiLocPoi = poi.trim();
      await p.setString('apiLocPoi', apiLocPoi);
      editedAddr = true;
    }
    if (place != null) {
      apiLocPlace = place.trim();
      await p.setString('apiLocPlace', apiLocPlace);
      editedAddr = true;
    }
    if (city != null) {
      apiLocCity = city.trim();
      await p.setString('apiLocCity', apiLocCity);
      editedAddr = true;
    }
    if (province != null) {
      apiLocProvince = province.trim();
      await p.setString('apiLocProvince', apiLocProvince);
      editedAddr = true;
    }
    if (address != null) {
      apiLocAddress = address.trim();
      await p.setString('apiLocAddress', apiLocAddress);
      editedAddr = true;
    }
    if (editedAddr) {
      apiLocSource = 'Manual';
      await p.setString('apiLocSource', apiLocSource);
    }
    if (hosts != null) {
      apiLocHosts = hosts
          .map(_normHost)
          .where((h) => h.isNotEmpty)
          .toSet()
          .toList()
        ..sort();
      await p.setStringList('apiLocHosts', apiLocHosts);
    }
    notifyListeners();
    await _pushLocationOverrideToCore();
    if (overrideAddress == true && (apiLocCity.isEmpty || apiLocAddress.isEmpty)) {
      unawaited(fetchAddressForCurrentCoords());
    }
  }

  /// Reverse-geocodes [mockLat], [mockLng] using native Android Geocoder first
  /// (consistent with Android app address formats: Tempat / Kecamatan / Kota / Provinsi / Alamat),
  /// with Nominatim OpenStreetMap as fallback.
  Future<void> fetchAddressForCurrentCoords() async {
    final seq = ++_geoReqSeq;
    final lat = mockLat;
    final lng = mockLng;
    final placeHint = _pendingPlaceHint;
    fetchingAddress = true;
    notifyListeners();
    try {
      String poi = '';
      String place = placeHint;
      String city = '';
      String prov = '';
      String addr = '';
      String source = '';

      // 1. Prefer native Android Geocoder for Android-consistent formatting
      try {
        final raw = await _ch.invokeMethod<dynamic>(
          'reverseGeocode',
          {'lat': lat, 'lng': lng},
        );
        if (seq != _geoReqSeq) return;
        if (raw is Map) {
          final locality = (raw['locality'] ?? '').toString().trim();
          final subLocality = (raw['subLocality'] ?? '').toString().trim();
          final featureName = (raw['featureName'] ?? '').toString().trim();
          final subAdminArea = (raw['subAdminArea'] ?? '').toString().trim();
          final adminArea = (raw['adminArea'] ?? '').toString().trim();
          final thoroughfare = (raw['thoroughfare'] ?? '').toString().trim();
          final addressLine = (raw['addressLine'] ?? '').toString().trim();

          poi = locality.isNotEmpty
              ? locality
              : subLocality.isNotEmpty
                  ? subLocality
                  : featureName.isNotEmpty
                      ? featureName
                      : subAdminArea;
          if (place.isEmpty) {
            place = featureName.isNotEmpty
                ? featureName
                : thoroughfare.isNotEmpty
                    ? thoroughfare
                    : addressLine.isNotEmpty
                        ? addressLine.split(',').first.trim()
                        : poi;
          }
          city = subAdminArea.isNotEmpty ? subAdminArea : locality;
          prov = adminArea;
          addr = addressLine.isNotEmpty
              ? addressLine
              : [
                  featureName,
                  thoroughfare,
                  subLocality,
                  locality,
                  subAdminArea,
                  adminArea,
                ].where((s) => s.isNotEmpty).toSet().join(', ');
          if (poi.isNotEmpty || place.isNotEmpty || city.isNotEmpty || prov.isNotEmpty || addr.isNotEmpty) {
            source = 'Geocoder';
          }
        }
      } catch (_) {}

      // 2. Fallback to Nominatim OSM if Android Geocoder unavailable or incomplete
      if (source.isEmpty || city.isEmpty || prov.isEmpty || addr.isEmpty || place.isEmpty) {
        final uri = Uri.https('nominatim.openstreetmap.org', '/reverse', {
          'lat': lat.toStringAsFixed(6),
          'lon': lng.toStringAsFixed(6),
          'format': 'jsonv2',
          'addressdetails': '1',
          'accept-language': 'id',
        });
        final client = HttpClient()..connectionTimeout = const Duration(seconds: 7);
        try {
          final req = await client.getUrl(uri);
          req.headers.set(HttpHeaders.userAgentHeader, 'WeHTTP-Android/1.2');
          final resp = await req.close().timeout(const Duration(seconds: 10));
          final body = await resp.transform(utf8.decoder).join();
          if (seq != _geoReqSeq) return;
          if (resp.statusCode == 200) {
            final j = jsonDecode(body);
            if (j is Map && j['address'] is Map) {
              final a = j['address'] as Map;
              final cc = (a['country_code'] ?? '').toString().toLowerCase();
              final district =
                  (a['city_district'] ?? a['municipality'] ?? '').toString().trim();
              final fallbackPoi = (a['suburb'] ??
                      a['village'] ??
                      a['town'] ??
                      j['name'] ??
                      '')
                  .toString()
                  .trim();
              String nomPoi = district.isNotEmpty ? district : fallbackPoi;
              if (district.isNotEmpty &&
                  cc == 'id' &&
                  !nomPoi.toLowerCase().startsWith('kec') &&
                  !nomPoi.toLowerCase().startsWith('kota ') &&
                  !nomPoi.toLowerCase().startsWith('kab')) {
                nomPoi = 'Kecamatan $nomPoi';
              }
              final nomPlace = (j['name'] ??
                      a['amenity'] ??
                      a['building'] ??
                      a['office'] ??
                      a['shop'] ??
                      a['road'] ??
                      '')
                  .toString()
                  .trim();
              final nomCity = (a['city'] ??
                      a['county'] ??
                      a['regency'] ??
                      a['town'] ??
                      '')
                  .toString()
                  .trim();
              final nomProv = (a['state'] ?? a['region'] ?? '').toString().trim();
              final nomAddr = (j['display_name'] ?? '').toString().trim();

              if (poi.isEmpty) poi = nomPoi;
              if (place.isEmpty) {
                place = nomPlace.isNotEmpty
                    ? nomPlace
                    : nomAddr.isNotEmpty
                        ? nomAddr.split(',').first.trim()
                        : nomPoi;
              }
              if (city.isEmpty) city = nomCity;
              if (prov.isEmpty) prov = nomProv;
              if (addr.isEmpty) addr = nomAddr;
              if (source.isEmpty &&
                  (poi.isNotEmpty || place.isNotEmpty || city.isNotEmpty || prov.isNotEmpty || addr.isNotEmpty)) {
                source = 'Nominatim';
              }
            }
          }
        } finally {
          client.close(force: true);
        }
      }

      if (seq != _geoReqSeq) return;
      if (poi.isNotEmpty || place.isNotEmpty || city.isNotEmpty || prov.isNotEmpty || addr.isNotEmpty) {
        apiLocPoi = poi;
        apiLocPlace = place;
        apiLocCity = city;
        apiLocProvince = prov;
        apiLocAddress = addr;
        apiLocSource = source;
        final p = await SharedPreferences.getInstance();
        await p.setString('apiLocPoi', apiLocPoi);
        await p.setString('apiLocPlace', apiLocPlace);
        await p.setString('apiLocCity', apiLocCity);
        await p.setString('apiLocProvince', apiLocProvince);
        await p.setString('apiLocAddress', apiLocAddress);
        await p.setString('apiLocSource', apiLocSource);
        await _pushLocationOverrideToCore();
      }
    } catch (_) {
    } finally {
      if (seq == _geoReqSeq) {
        fetchingAddress = false;
        notifyListeners();
      }
    }
  }

  Future<void> setMapLayer(String layer) async {
    mapLayer = layer;
    notifyListeners();
    (await SharedPreferences.getInstance()).setString('mapLayer', layer);
  }

  Future<String?> startMockLocation() async {
    mockLocError = null;
    await refreshMockLocationStatus();
    if (!hasLocationPermission) {
      final granted = await requestLocationPermission();
      if (!granted) {
        mockLocError = 'Izin lokasi diperlukan untuk menjalankan Mock Location.';
        notifyListeners();
        return mockLocError;
      }
    }
    if (!isMockAppSelected) {
      mockLocError = 'Pilih We HTTP sebagai aplikasi Mock Location di Developer Options.';
      notifyListeners();
      return mockLocError;
    }
    try {
      await _ch.invokeMethod('startMockLocation', _mockLocationArgs());
      mockLocState = 'running';
      notifyListeners();
      return null;
    } on PlatformException catch (e) {
      mockLocError = e.message ?? e.code;
      notifyListeners();
      return mockLocError;
    } catch (e) {
      mockLocError = '$e';
      notifyListeners();
      return mockLocError;
    }
  }

  Future<void> stopMockLocation() async {
    mockLocError = null;
    try {
      await _ch.invokeMethod('stopMockLocation');
    } catch (_) {}
    mockLocState = 'stopped';
    notifyListeners();
  }

  Future<void> saveLocationPreset(String name, double lat, double lng) async {
    final trimmed = name.trim();
    if (trimmed.isEmpty) return;
    final id = 'loc_${DateTime.now().millisecondsSinceEpoch}';
    savedLocations = [
      SavedLocation(id: id, name: trimmed, lat: lat, lng: lng),
      ...savedLocations,
    ];
    notifyListeners();
    await _persistSavedLocations();
  }

  Future<void> deleteLocationPreset(String id) async {
    savedLocations = savedLocations.where((e) => e.id != id).toList();
    notifyListeners();
    await _persistSavedLocations();
  }

  Future<void> _persistSavedLocations() async {
    final p = await SharedPreferences.getInstance();
    await p.setString(
      'savedLocations',
      jsonEncode(savedLocations.map((e) => e.toJson()).toList()),
    );
  }

  @override
  void dispose() {
    _poll?.cancel();
    _vpnSub?.cancel();
    _mockLocSub?.cancel();
    super.dispose();
  }
}

String fmtBytes(int b) {
  if (b < 1024) return '$b B';
  if (b < 1024 * 1024) return '${(b / 1024).toStringAsFixed(1)} KB';
  return '${(b / 1024 / 1024).toStringAsFixed(1)} MB';
}
