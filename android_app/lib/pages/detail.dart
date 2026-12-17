import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../core.dart';
import '../json_code.dart';
import '../main.dart';
import '../theme.dart';
import '../widgets.dart';

class DetailPage extends StatefulWidget {
  final ExSummary summary;
  const DetailPage({super.key, required this.summary});
  @override
  State<DetailPage> createState() => _DetailPageState();
}

class _DetailPageState extends State<DetailPage> {
  Map<String, dynamic>? _full;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_full == null) {
      CoreScope.of(context).getExchange(widget.summary.id).then((v) {
        if (mounted) setState(() => _full = v ?? {});
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    // Prefer the freshly fetched record: the summary may still say pending.
    final ex = _full != null && _full!['id'] != null && _full!['error'] == null
        ? ExSummary.fromJson(_full!)
        : widget.summary;
    final p = Pal.of(context);
    return Scaffold(
      appBar: AppBar(
        title: Text(ex.failed ? 'Failed HTTPS request' : '${ex.method} ${ex.host}',
            maxLines: 1, overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
        actions: [
          IconButton(
            tooltip: 'Copy URL',
            icon: const Icon(Icons.link),
            onPressed: () {
              Clipboard.setData(ClipboardData(text: ex.url));
              ScaffoldMessenger.of(context)
                  .showSnackBar(const SnackBar(content: Text('URL copied')));
            },
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(12, 4, 12, 24),
        children: ex.failed
            ? [_FailedCard(ex: ex, full: _full)]
            : [
                _Card(
                  title: 'REQUEST',
                  accent: methodColor(ex.method),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    if (ex.closedByRule) ...[
                      Row(children: [
                        Container(
                          padding: const EdgeInsets.symmetric(
                              horizontal: 8, vertical: 3),
                          decoration: BoxDecoration(
                            color: Pal.red.withValues(alpha: 0.16),
                            borderRadius: BorderRadius.circular(3),
                            border: Border.all(
                                color: Pal.red.withValues(alpha: 0.45)),
                          ),
                          child: const Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Icon(Icons.edit_outlined,
                                  size: 13, color: Pal.red),
                              SizedBox(width: 5),
                              Text('Connection close',
                                  style: TextStyle(
                                      color: Pal.red,
                                      fontSize: 11.5,
                                      fontWeight: FontWeight.w700)),
                            ],
                          ),
                        ),
                      ]),
                      const SizedBox(height: 8),
                    ],
                    Row(children: [
                      Pill(ex.method, methodColor(ex.method)),
                      const SizedBox(width: 8),
                      Expanded(
                          child: SelectableText(ex.url,
                              style: mono.copyWith(color: p.text))),
                    ]),
                    ..._headers(context, _part('request')),
                  ]),
                ),
                const SizedBox(height: 10),
                _BodyCard(title: 'REQUEST BODY', part: _part('request')),
                const SizedBox(height: 10),
                _Card(
                  title: 'RESPONSE',
                  accent: ex.closedByRule
                      ? Pal.red
                      : ex.requestError
                          ? Pal.warn
                          : statusColor(ex.status),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Row(children: [
                      Pill(
                          ex.closedByRule
                              ? 'CLOSED'
                              : ex.aborted
                                  ? 'ABORTED'
                                  : ex.requestError
                                      ? 'ERROR'
                                      : '${ex.status ?? '—'}',
                          ex.closedByRule
                              ? Pal.red
                              : ex.requestError
                                  ? Pal.warn
                                  : statusColor(ex.status)),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                            [
                              if (ex.durationMs != null) '${ex.durationMs} ms',
                              if (!ex.requestError) fmtBytes(ex.respBytes),
                              if (ex.mime != null) ex.mime!,
                            ].join(' · '),
                            style: TextStyle(color: p.muted, fontSize: 13)),
                      ),
                    ]),
                    if (ex.requestError && ex.error != null) ...[
                      const SizedBox(height: 10),
                      if (ex.closedByRule) ...[
                        Text(
                          'The connection failed before a response could be completed with error:',
                          style: TextStyle(color: p.muted, fontSize: 12.5),
                        ),
                        const SizedBox(height: 6),
                        SelectableText(
                          'E_RULE_CLOSE: ${ex.error!}',
                          style: mono.copyWith(color: p.text, fontSize: 12.5),
                        ),
                      ] else
                        Text(
                            ex.aborted
                                ? '${ex.error}. The server took longer than the app was willing to wait.'
                                : ex.error!,
                            style: TextStyle(color: p.text, fontSize: 13)),
                    ],
                    ..._headers(context, _part('response')),
                  ]),
                ),
                const SizedBox(height: 10),
                _BodyCard(title: 'RESPONSE BODY', part: _part('response')),
              ],
      ),
    );
  }

  Map<String, dynamic>? _part(String k) {
    final v = _full?[k];
    return v is Map ? Map<String, dynamic>.from(v) : null;
  }

  List<Widget> _headers(BuildContext context, Map<String, dynamic>? part) {
    final p = Pal.of(context);
    if (_full == null) {
      return [const Padding(
          padding: EdgeInsets.only(top: 12),
          child: LinearProgressIndicator(minHeight: 2))];
    }
    final hs = normalizeHeaders(part?['headers']);
    if (hs.isEmpty) return [];
    return [
      const SizedBox(height: 12),
      for (final h in hs)
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 3),
          child: SelectableText.rich(TextSpan(children: [
            TextSpan(
                text: '${h.key}: ',
                style: mono.copyWith(
                    color: Pal.lightBlue, fontWeight: FontWeight.w700)),
            TextSpan(text: h.value, style: mono.copyWith(color: p.text)),
          ])),
        ),
    ];
  }
}

/// Accepts {"k":"v"}, [["k","v"]] or [{"name":..,"value":..}].
List<MapEntry<String, String>> normalizeHeaders(dynamic h) {
  final out = <MapEntry<String, String>>[];
  if (h is Map) {
    h.forEach((k, v) {
      if (v is List) {
        for (final x in v) {
          out.add(MapEntry('$k', '$x'));
        }
      } else {
        out.add(MapEntry('$k', '$v'));
      }
    });
  } else if (h is List) {
    for (final x in h) {
      if (x is List && x.length >= 2) out.add(MapEntry('${x[0]}', '${x[1]}'));
      if (x is Map) out.add(MapEntry('${x['name'] ?? x['key']}', '${x['value']}'));
    }
  }
  return out;
}

class _Card extends StatelessWidget {
  final String title;
  final Color accent;
  final Widget child;
  const _Card({required this.title, required this.accent, required this.child});
  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return Panel(
      padding: EdgeInsets.zero,
      child: Container(
        decoration: BoxDecoration(
            border: Border(left: BorderSide(color: accent, width: 4))),
        padding: const EdgeInsets.fromLTRB(14, 12, 14, 14),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title,
              style: TextStyle(
                  color: p.muted,
                  fontSize: 12,
                  fontWeight: FontWeight.w800,
                  letterSpacing: 1)),
          const SizedBox(height: 10),
          child,
        ]),
      ),
    );
  }
}

class _BodyCard extends StatefulWidget {
  final String title;
  final Map<String, dynamic>? part;
  const _BodyCard({required this.title, required this.part});
  @override
  State<_BodyCard> createState() => _BodyCardState();
}

class _BodyCardState extends State<_BodyCard> {
  bool _pretty = true;

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final part = widget.part;
    if (part == null) return const SizedBox.shrink();
    String? body = part['body'] as String?;
    final b64 = part['bodyBase64'] as String? ??
        (part['bodyEncoding'] == 'base64' ? body : null);
    var binary = false;
    if (b64 != null) {
      try {
        body = utf8.decode(base64Decode(b64));
      } catch (_) {
        binary = true;
        body = '${base64Decode(b64).length} bytes of binary data';
      }
    }
    if (body == null || body.isEmpty) return const SizedBox.shrink();

    var shown = body;
    var isJson = false;
    if (!binary) {
      try {
        final j = jsonDecode(body);
        isJson = true;
        if (_pretty) shown = const JsonEncoder.withIndent('  ').convert(j);
      } catch (_) {}
    }

    return _Card(
      title: widget.title,
      accent: p.border,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          if (isJson) Pill('JSON', Pal.lightBlue),
          const Spacer(),
          if (isJson)
            TextButton(
                onPressed: () => setState(() => _pretty = !_pretty),
                child: Text(_pretty ? 'Raw' : 'Pretty')),
          TextButton(
              onPressed: () => Clipboard.setData(ClipboardData(text: body!)),
              child: const Text('Copy')),
        ]),
        if (isJson)
          JsonCodeView(text: shown, maxHeight: 420)
        else
          Container(
            width: double.infinity,
            constraints: const BoxConstraints(maxHeight: 420),
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
                color: p.input, borderRadius: BorderRadius.circular(4)),
            child: SingleChildScrollView(
              child: SelectableText(
                  shown.length > 200000
                      ? '${shown.substring(0, 200000)}\n… truncated'
                      : shown,
                  style: mono.copyWith(color: p.text)),
            ),
          ),
      ]),
    );
  }
}

/// Same structure as HTTP Toolkit's failed TLS card: details, cause, solutions.
class _FailedCard extends StatelessWidget {
  final ExSummary ex;
  final Map<String, dynamic>? full;
  const _FailedCard({required this.ex, required this.full});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final core = CoreScope.of(context);
    final isPassthrough = core.isPassthroughHost(ex.host);
    final closed = (ex.error ?? '').toLowerCase().contains('closed');
    TextStyle h = TextStyle(
        color: p.muted,
        fontSize: 12,
        fontWeight: FontWeight.w800,
        letterSpacing: 1);
    TextStyle body = TextStyle(color: p.text, fontSize: 14, height: 1.45);

    return _Card(
      title: 'FAILED HTTPS REQUEST',
      accent: Pal.red,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          const Pill('ANDROID', Pal.green),
          const SizedBox(width: 8),
          Expanded(
              child: Text(ex.host,
                  style: TextStyle(
                      color: p.text, fontSize: 18, fontWeight: FontWeight.w700))),
        ]),
        const SizedBox(height: 16),
        Text('DETAILS', style: h),
        const SizedBox(height: 6),
        Text(
            closed
                ? 'The client closed the connection during the TLS handshake with ${ex.host}:${ex.port}.'
                : 'The client rejected the certificate We HTTP presented for ${ex.host}:${ex.port}.',
            style: body),
        const SizedBox(height: 16),
        Text('CAUSE', style: h),
        const SizedBox(height: 6),
        Text(
            'This app does not trust the We HTTP CA. Since Android 7, apps ignore user-installed CAs unless their network security config opts in. Some apps also pin certificates.',
            style: body),
        const SizedBox(height: 16),
        Text('SOLUTIONS', style: h),
        const SizedBox(height: 6),
        Text('• If you control the app, add the user CA to its network_security_config (debug builds).', style: body),
        Text('• On a rooted phone or emulator, install the CA into the system store.', style: body),
        Text('• For pinned apps, disable pinning with a debug build or Frida.', style: body),
        Text('• Or pass through this host without decrypting so the app keeps working.', style: body),
        if (ex.host.isNotEmpty && ex.host != 'unknown') ...[
          const SizedBox(height: 14),
          Wrap(spacing: 8, runSpacing: 8, children: [
            if (!isPassthrough)
              OutlinedButton.icon(
                icon: const Icon(Icons.alt_route, size: 16),
                label: Text('Pass through ${ex.host}'),
                style: OutlinedButton.styleFrom(
                  foregroundColor: p.text,
                  side: BorderSide(color: p.border),
                ),
                onPressed: () async {
                  await core.addPassthroughHost(ex.host);
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
                      content: Text('${ex.host} added to TLS passthrough'),
                    ));
                  }
                },
              )
            else
              OutlinedButton.icon(
                icon: const Icon(Icons.check_circle_outline, size: 16, color: Pal.green),
                label: Text('Passing through ${ex.host} (remove)'),
                style: OutlinedButton.styleFrom(
                  foregroundColor: Pal.green,
                  side: BorderSide(color: Pal.green.withValues(alpha: 0.5)),
                ),
                onPressed: () async {
                  await core.removePassthroughHost(ex.host);
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
                      content: Text('${ex.host} removed from TLS passthrough'),
                    ));
                  }
                },
              ),
          ]),
        ],
        if (ex.error != null) ...[
          const SizedBox(height: 16),
          Text('HANDSHAKE DETAIL', style: h),
          const SizedBox(height: 6),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
                color: p.input, borderRadius: BorderRadius.circular(4)),
            child: SelectableText(ex.error!, style: mono.copyWith(color: p.text)),
          ),
        ],
      ]),
    );
  }
}
