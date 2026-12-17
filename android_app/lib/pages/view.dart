import 'package:flutter/material.dart';

import '../core.dart';
import '../main.dart';
import '../theme.dart';
import 'detail.dart';

class ViewPage extends StatefulWidget {
  const ViewPage({super.key});
  @override
  State<ViewPage> createState() => _ViewPageState();
}

class _ViewPageState extends State<ViewPage> {
  final _scroll = ScrollController();
  bool _follow = true;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(() {
      if (!_scroll.hasClients) return;
      final atEnd =
          _scroll.position.pixels >= _scroll.position.maxScrollExtent - 40;
      if (atEnd != _follow) setState(() => _follow = atEnd);
    });
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);
    final rows = core.visible;

    if (_follow) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (_scroll.hasClients) {
          _scroll.jumpTo(_scroll.position.maxScrollExtent);
        }
      });
    }

    return Column(children: [
      // Column header, like the desktop table header
      Container(
        color: p.surface,
        padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
        child: Row(children: [
          SizedBox(
              width: 62,
              child: Text('METHOD',
                  style: _hdr(p))),
          SizedBox(width: 44, child: Text('STATUS', style: _hdr(p))),
          Expanded(child: Text('HOST & PATH', style: _hdr(p))),
        ]),
      ),
      Expanded(
        child: rows.isEmpty
            ? _Empty(hasFilter: core.filter.isNotEmpty)
            : ListView.builder(
                controller: _scroll,
                itemCount: rows.length,
                itemExtent: 56,
                itemBuilder: (c, i) => _Row(ex: rows[i], zebra: i.isOdd),
              ),
      ),
      // Bottom filter bar, like the desktop footer
      Container(
        color: p.surface,
        padding: const EdgeInsets.fromLTRB(8, 6, 4, 6),
        child: Row(children: [
          Expanded(
            child: TextField(
              onChanged: core.setFilter,
              style: TextStyle(color: p.text, fontSize: 14),
              decoration: const InputDecoration(
                  hintText: 'Filter by URL, method or status',
                  prefixIcon: Icon(Icons.search, size: 20)),
            ),
          ),
          IconButton(
              tooltip: core.paused ? 'Resume' : 'Pause',
              onPressed: core.togglePause,
              icon: Icon(core.paused ? Icons.play_arrow : Icons.pause,
                  color: core.paused ? Pal.pop : Pal.lightBlue)),
          IconButton(
              tooltip: 'Clear',
              onPressed: core.clear,
              icon: const Icon(Icons.delete_outline, color: Pal.lightBlue)),
        ]),
      ),
    ]);
  }

  TextStyle _hdr(Pal p) => TextStyle(
      color: p.muted,
      fontSize: 11,
      fontWeight: FontWeight.w800,
      letterSpacing: 0.8);
}

class _Row extends StatelessWidget {
  final ExSummary ex;
  final bool zebra;
  const _Row({required this.ex, required this.zebra});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    void open() => Navigator.of(context)
        .push(MaterialPageRoute(builder: (_) => DetailPage(summary: ex)));

    if (ex.failed) {
      // Full-width notice row, same as desktop "Certificate rejected" rows.
      return Material(
        color: Pal.red.withValues(alpha: 0.07),
        child: InkWell(
          onTap: open,
          child: Container(
            decoration: BoxDecoration(
                border: Border(
                    top: BorderSide(color: Pal.red.withValues(alpha: 0.5)))),
            padding: const EdgeInsets.symmetric(horizontal: 12),
            alignment: Alignment.centerLeft,
            child: Row(children: [
              const Icon(Icons.gpp_bad_outlined, color: Pal.red, size: 18),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  _tlsText(ex),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: p.text, fontSize: 13),
                ),
              ),
            ]),
          ),
        ),
      );
    }

    return Material(
      color: zebra ? p.lowlight.withValues(alpha: 0.5) : Colors.transparent,
      child: InkWell(
        onTap: open,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12),
          child: Row(children: [
            Container(
                width: 3, height: 32, color: methodColor(ex.method)),
            const SizedBox(width: 8),
            SizedBox(
              width: 51,
              child: Text(ex.method,
                  style: TextStyle(
                      color: methodColor(ex.method),
                      fontWeight: FontWeight.w800,
                      fontSize: 12.5)),
            ),
            SizedBox(
              width: 44,
              child: ex.requestError
                  ? Align(
                      alignment: Alignment.centerLeft,
                      child: Tooltip(
                          message: ex.error ?? 'Closed',
                          child: Icon(
                            ex.closedByRule
                                ? Icons.cancel_outlined
                                : Icons.block,
                            size: 18,
                            color: ex.closedByRule ? Pal.red : p.muted,
                          )))
                  : ex.state == 'pending'
                  ? Align(
                      alignment: Alignment.centerLeft,
                      child: SizedBox(
                          width: 14,
                          height: 14,
                          child: CircularProgressIndicator(
                              strokeWidth: 2, color: p.muted)))
                  : Text('${ex.status ?? '—'}',
                      style: TextStyle(
                          color: statusColor(ex.status),
                          fontWeight: FontWeight.w800,
                          fontSize: 13)),
            ),
            Expanded(
              child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(ex.host,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                            color: p.text,
                            fontSize: 13.5,
                            fontWeight: FontWeight.w600)),
                    Text(ex.path.isEmpty ? '/' : ex.path,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: mono.copyWith(color: p.muted, fontSize: 12)),
                  ]),
            ),
            if (ex.durationMs != null)
              Padding(
                padding: const EdgeInsets.only(left: 8),
                child: Text('${ex.durationMs}ms',
                    style: TextStyle(color: p.muted, fontSize: 11)),
              ),
          ]),
        ),
      ),
    );
  }
}

String _tlsText(ExSummary ex) {
  final e = (ex.error ?? '').toLowerCase();
  if (e.contains('closed') || e.contains('eof') || e.contains('reset')) {
    return 'Connection closed during the TLS handshake with ${ex.host}';
  }
  if (ex.state == 'error' && !ex.tlsFailed) {
    return 'Request to ${ex.host} failed: ${ex.error ?? 'unknown error'}';
  }
  return 'Certificate rejected for connection to ${ex.host}';
}

class _Empty extends StatelessWidget {
  final bool hasFilter;
  const _Empty({required this.hasFilter});
  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Icon(hasFilter ? Icons.filter_alt_off : Icons.wifi_tethering,
              size: 56, color: p.muted.withValues(alpha: 0.6)),
          const SizedBox(height: 14),
          Text(hasFilter ? 'Nothing matches this filter' : 'No traffic yet',
              style: TextStyle(
                  color: p.text, fontSize: 18, fontWeight: FontWeight.w700)),
          const SizedBox(height: 6),
          Text(
              hasFilter
                  ? 'Try a shorter filter.'
                  : 'Start intercepting on the Intercept tab, then open any app.',
              textAlign: TextAlign.center,
              style: TextStyle(color: p.muted)),
        ]),
      ),
    );
  }
}
