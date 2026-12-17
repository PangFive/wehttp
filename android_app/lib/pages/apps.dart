import 'package:flutter/material.dart';

import '../core.dart';
import '../main.dart';
import '../theme.dart';

/// Pick which apps go through the VPN. Map Mobile BPKP is pinned first.
class AppPickerPage extends StatefulWidget {
  const AppPickerPage({super.key});
  @override
  State<AppPickerPage> createState() => _AppPickerPageState();
}

class _AppPickerPageState extends State<AppPickerPage> {
  late Set<String> _sel;
  String _q = '';
  bool _init = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (!_init) {
      final core = CoreScope.of(context);
      _sel = {...core.selectedApps};
      core.loadApps();
      _init = true;
    }
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);
    final all = core.installedApps;
    var list = (all ?? const <AppInfo>[])
        .where((a) =>
            _q.isEmpty ||
            a.label.toLowerCase().contains(_q) ||
            a.pkg.toLowerCase().contains(_q))
        .toList();
    // Pinned: BPKP first, then selected, then the rest alphabetically.
    int rank(AppInfo a) =>
        a.pkg == bpkpPackage ? 0 : (_sel.contains(a.pkg) ? 1 : 2);
    list.sort((a, b) {
      final r = rank(a).compareTo(rank(b));
      return r != 0 ? r : a.label.toLowerCase().compareTo(b.label.toLowerCase());
    });

    return Scaffold(
      appBar: AppBar(
        title: Text('Choose apps (${_sel.length})',
            style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
        actions: [
          if (_sel.isNotEmpty)
            TextButton(
                onPressed: () => setState(() => _sel.clear()),
                child: const Text('Clear')),
        ],
      ),
      body: Column(children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
          child: TextField(
            onChanged: (v) => setState(() => _q = v.trim().toLowerCase()),
            style: TextStyle(color: p.text),
            decoration: const InputDecoration(
                hintText: 'Search apps', prefixIcon: Icon(Icons.search, size: 20)),
          ),
        ),
        Expanded(
          child: all == null
              ? const Center(child: CircularProgressIndicator())
              : ListView.builder(
                  itemCount: list.length,
                  itemBuilder: (c, i) {
                    final a = list[i];
                    final on = _sel.contains(a.pkg);
                    return CheckboxListTile(
                      value: on,
                      activeColor: Pal.pop,
                      onChanged: (v) => setState(
                          () => v == true ? _sel.add(a.pkg) : _sel.remove(a.pkg)),
                      secondary: a.icon != null
                          ? Image.memory(a.icon!, width: 36, height: 36)
                          : Icon(Icons.android, color: p.muted, size: 36),
                      title: Row(children: [
                        Flexible(
                          child: Text(a.label,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                  color: p.text, fontWeight: FontWeight.w600)),
                        ),
                        if (a.pkg == bpkpPackage) ...[
                          const SizedBox(width: 6),
                          Container(
                            padding: const EdgeInsets.symmetric(
                                horizontal: 5, vertical: 1),
                            decoration: BoxDecoration(
                                color: Pal.pop.withValues(alpha: 0.16),
                                borderRadius: BorderRadius.circular(3)),
                            child: const Text('TEST TARGET',
                                style: TextStyle(
                                    color: Pal.pop,
                                    fontSize: 10,
                                    fontWeight: FontWeight.w800)),
                          ),
                        ],
                      ]),
                      subtitle: Text(a.pkg,
                          overflow: TextOverflow.ellipsis,
                          style: mono.copyWith(color: p.muted, fontSize: 11.5)),
                    );
                  },
                ),
        ),
        SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: SizedBox(
              width: double.infinity,
              height: 48,
              child: FilledButton(
                onPressed: _sel.isEmpty
                    ? null
                    : () async {
                        await core.setScope(all: false, apps: {..._sel});
                        if (context.mounted) Navigator.pop(context);
                      },
                child: Text(_sel.isEmpty
                    ? 'Pick at least one app'
                    : 'Intercept ${_sel.length} app${_sel.length == 1 ? '' : 's'}'),
              ),
            ),
          ),
        ),
      ]),
    );
  }
}
