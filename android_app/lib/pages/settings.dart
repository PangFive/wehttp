import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../core.dart';
import '../main.dart';
import '../theme.dart';
import '../widgets.dart';

class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key});

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);

    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 20, 16, 24),
      children: [
        Text('Settings',
            style: TextStyle(
                fontSize: 26,
                fontWeight: FontWeight.w800,
                color: p.text,
                letterSpacing: -0.5)),
        const SizedBox(height: 20),
        SectionLabel('THEME'),
        const SizedBox(height: 8),
        Row(children: [
          Expanded(
              child: _ThemeCard(
                  pal: Pal.darkPal,
                  label: 'Dark',
                  selected: core.darkTheme,
                  onTap: () => core.setDark(true))),
          const SizedBox(width: 12),
          Expanded(
              child: _ThemeCard(
                  pal: Pal.lightPal,
                  label: 'Light',
                  selected: !core.darkTheme,
                  onTap: () => core.setDark(false))),
        ]),
        const SizedBox(height: 24),
        SectionLabel('PROXY'),
        const SizedBox(height: 8),
        Panel(
          child: Row(children: [
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text('Local proxy port',
                    style: TextStyle(color: p.text, fontWeight: FontWeight.w700)),
                const SizedBox(height: 2),
                Text('Explicit HTTP proxy on 127.0.0.1, for apps you configure by hand.',
                    style: TextStyle(color: p.muted, fontSize: 13)),
              ]),
            ),
            const SizedBox(width: 12),
            SizedBox(
              width: 92,
              child: TextFormField(
                initialValue: '${core.proxyPort}',
                keyboardType: TextInputType.number,
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                style: mono.copyWith(color: p.text, fontSize: 14),
                onFieldSubmitted: (v) {
                  final n = int.tryParse(v);
                  if (n != null && n > 1023 && n < 65536) core.setPort(n);
                },
              ),
            ),
          ]),
        ),
        const SizedBox(height: 24),
        SectionLabel('TLS PASSTHROUGH'),
        const SizedBox(height: 8),
        Panel(
          padding: EdgeInsets.zero,
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 12, 12),
              child: Row(children: [
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text('Auto-passthrough TLS-failed hosts',
                        style: TextStyle(color: p.text, fontWeight: FontWeight.w700)),
                    const SizedBox(height: 2),
                    Text(
                        'Automatically tunnel hosts that reject We HTTP\'s CA (e.g. pinned domains) without decrypting so apps keep working.',
                        style: TextStyle(color: p.muted, fontSize: 13)),
                  ]),
                ),
                const SizedBox(width: 8),
                Switch(
                  value: core.autoPassthroughTls,
                  activeThumbColor: Pal.pop,
                  onChanged: (v) => core.setAutoPassthroughTls(v),
                ),
              ]),
            ),
            Divider(height: 1, color: p.border),
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 12, 10),
              child: Row(children: [
                Expanded(
                  child: Text(
                    'Passthrough hosts (${core.passthroughHosts.length})',
                    style: TextStyle(
                        color: p.muted,
                        fontSize: 12,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 0.4),
                  ),
                ),
                if (core.passthroughHosts.isNotEmpty)
                  TextButton(
                    onPressed: () => core.clearPassthroughHosts(),
                    style: TextButton.styleFrom(
                        foregroundColor: Pal.red,
                        padding: const EdgeInsets.symmetric(horizontal: 8),
                        minimumSize: const Size(0, 32),
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap),
                    child: const Text('Clear all', style: TextStyle(fontSize: 12)),
                  ),
                TextButton.icon(
                  onPressed: () => _showAddHostDialog(context, core),
                  icon: const Icon(Icons.add, size: 16),
                  label: const Text('Add host', style: TextStyle(fontSize: 12)),
                  style: TextButton.styleFrom(
                      foregroundColor: Pal.blue,
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      minimumSize: const Size(0, 32),
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap),
                ),
              ]),
            ),
            if (core.passthroughHosts.isEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 0, 16, 14),
                child: Text(
                  'No passthrough hosts. You can add one manually (supports *.domain.com) or from a failed HTTPS request card.',
                  style: TextStyle(color: p.muted, fontSize: 12.5),
                ),
              )
            else
              ...core.passthroughHosts.map((h) => Column(children: [
                    Divider(height: 1, color: p.border),
                    Padding(
                      padding: const EdgeInsets.fromLTRB(16, 6, 8, 6),
                      child: Row(children: [
                        Icon(Icons.alt_route, size: 16, color: p.muted),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Text(h,
                              style: mono.copyWith(color: p.text, fontSize: 13),
                              overflow: TextOverflow.ellipsis),
                        ),
                        IconButton(
                          icon: Icon(Icons.close, size: 18, color: p.muted),
                          tooltip: 'Remove',
                          visualDensity: VisualDensity.compact,
                          onPressed: () => core.removePassthroughHost(h),
                        ),
                      ]),
                    ),
                  ])),
          ]),
        ),
        const SizedBox(height: 24),
        SectionLabel('CERTIFICATE AUTHORITY'),
        const SizedBox(height: 8),
        Panel(
          padding: EdgeInsets.zero,
          child: Column(children: [
            SetupRow(
              icon: Icons.download_outlined,
              title: 'Export & install CA',
              subtitle: 'Saves we-http-ca.crt to Downloads and opens Security settings.',
              onTap: () async {
                final path = await core.installCa();
                if (context.mounted && path != null) {
                  ScaffoldMessenger.of(context)
                      .showSnackBar(SnackBar(content: Text('Saved to $path')));
                }
              },
            ),
            Divider(height: 1, color: p.border),
            SetupRow(
              icon: Icons.copy_all_outlined,
              title: 'Copy CA certificate (PEM)',
              subtitle: 'For adb push to the system store on rooted devices.',
              onTap: () async {
                final pem = await core.caPem();
                if (pem == null) return;
                await Clipboard.setData(ClipboardData(text: pem));
                if (context.mounted) {
                  ScaffoldMessenger.of(context)
                      .showSnackBar(const SnackBar(content: Text('PEM copied')));
                }
              },
            ),
          ]),
        ),
        const SizedBox(height: 24),
        const SectionLabel('AI ASSISTANT (GEMINI)'),
        const SizedBox(height: 8),
        Panel(
          padding: EdgeInsets.zero,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SetupRow(
                icon: Icons.auto_awesome,
                title: 'Gemini API Key',
                subtitle: core.geminiApiKey.isEmpty
                    ? 'Belum diatur · Ketuk untuk memasukkan API Key dari aistudio.google.com'
                    : 'Tersimpan (${core.geminiApiKey.length > 8 ? '${core.geminiApiKey.substring(0, 6)}••••' : '••••'})',
                onTap: () => _showGeminiKeyDialog(context, core),
              ),
              Divider(height: 1, color: p.border),
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 12, 16, 14),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Model Gemini (${core.geminiModels.length})',
                            style: TextStyle(
                              color: p.text,
                              fontWeight: FontWeight.w700,
                              fontSize: 14,
                            ),
                          ),
                        ),
                        TextButton.icon(
                          onPressed: (core.syncingGeminiModels ||
                                  core.geminiApiKey.isEmpty)
                              ? null
                              : () async {
                                  final err = await core.syncGeminiModels();
                                  if (!context.mounted) return;
                                  ScaffoldMessenger.of(context).showSnackBar(
                                    SnackBar(
                                      content: Text(
                                        err == null
                                            ? 'Tersinkron ${core.geminiModels.length} model Gemini'
                                            : 'Gagal sinkron model: $err',
                                      ),
                                      backgroundColor:
                                          err != null ? Pal.red : null,
                                    ),
                                  );
                                },
                          icon: core.syncingGeminiModels
                              ? const SizedBox(
                                  width: 14,
                                  height: 14,
                                  child: CircularProgressIndicator(
                                      strokeWidth: 2),
                                )
                              : const Icon(Icons.sync, size: 16),
                          label: Text(
                            core.syncingGeminiModels
                                ? 'Menyinkronkan…'
                                : 'Sinkron model',
                            style: const TextStyle(fontSize: 12),
                          ),
                          style: TextButton.styleFrom(
                            foregroundColor: Pal.lightBlue,
                            padding: const EdgeInsets.symmetric(horizontal: 8),
                            minimumSize: const Size(0, 32),
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          ),
                        ),
                      ],
                    ),
                    if (core.geminiModelsError != null) ...[
                      const SizedBox(height: 4),
                      Text(
                        core.geminiModelsError!,
                        style: const TextStyle(color: Pal.red, fontSize: 12),
                      ),
                    ],
                    const SizedBox(height: 8),
                    Wrap(
                      spacing: 8,
                      runSpacing: 8,
                      children: [
                        for (final m in core.geminiModels)
                          ChoiceChip(
                            label:
                                Text(m, style: const TextStyle(fontSize: 12)),
                            selected: core.geminiModel == m,
                            onSelected: (_) => core.setGeminiConfig(model: m),
                          ),
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
        const SizedBox(height: 24),
        Center(
          child: Text(
              core.nativeReady ? 'We HTTP · core loaded' : 'We HTTP · core not loaded',
              style: TextStyle(color: p.muted, fontSize: 12)),
        ),
      ],
    );
  }
}

Future<void> _showAddHostDialog(BuildContext context, Core core) async {
  final ctrl = TextEditingController();
  final p = Pal.of(context);
  final host = await showDialog<String>(
    context: context,
    builder: (ctx) => AlertDialog(
      backgroundColor: p.surface,
      title: Text('Add passthrough host', style: TextStyle(color: p.text)),
      content: TextField(
        controller: ctrl,
        autofocus: true,
        style: mono.copyWith(color: p.text, fontSize: 14),
        decoration: InputDecoration(
          hintText: 'e.g. clients4.google.com or *.firebaseio.com',
          hintStyle: TextStyle(color: p.muted, fontSize: 13),
        ),
        onSubmitted: (v) => Navigator.pop(ctx, v),
      ),
      actions: [
        TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text('Cancel', style: TextStyle(color: p.muted))),
        FilledButton(
            onPressed: () => Navigator.pop(ctx, ctrl.text),
            child: const Text('Add')),
      ],
    ),
  );
  ctrl.dispose();
  if (host != null && host.trim().isNotEmpty) {
    await core.addPassthroughHost(host);
  }
}

Future<void> _showGeminiKeyDialog(BuildContext context, Core core) async {
  final ctrl = TextEditingController(text: core.geminiApiKey);
  final p = Pal.of(context);
  final saved = await showDialog<String>(
    context: context,
    builder: (ctx) => AlertDialog(
      backgroundColor: p.surface,
      title: Text('Gemini API Key', style: TextStyle(color: p.text)),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            'Buat API key gratis di aistudio.google.com/apikey. Key disimpan lokal di perangkat ini.',
            style: TextStyle(color: p.muted, fontSize: 12.5),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: ctrl,
            autofocus: true,
            obscureText: true,
            style: mono.copyWith(color: p.text, fontSize: 13.5),
            decoration: InputDecoration(
              hintText: 'AIza...',
              hintStyle: TextStyle(color: p.muted, fontSize: 13),
            ),
            onSubmitted: (v) => Navigator.pop(ctx, v),
          ),
        ],
      ),
      actions: [
        if (core.geminiApiKey.isNotEmpty)
          TextButton(
            onPressed: () => Navigator.pop(ctx, ''),
            child: const Text('Hapus', style: TextStyle(color: Pal.red)),
          ),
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
  if (saved != null) {
    await core.setGeminiConfig(apiKey: saved);
    if (context.mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(saved.trim().isEmpty
              ? 'Gemini API Key dihapus'
              : 'Gemini API Key disimpan'),
        ),
      );
    }
  }
}

class _ThemeCard extends StatelessWidget {
  final Pal pal;
  final String label;
  final bool selected;
  final VoidCallback onTap;
  const _ThemeCard(
      {required this.pal,
      required this.label,
      required this.selected,
      required this.onTap});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    Widget sw(Color c) => Expanded(child: Container(height: 26, color: c));
    return Material(
      color: p.surface,
      borderRadius: BorderRadius.circular(4),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(4),
        child: Container(
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(4),
            border: Border.all(
                color: selected ? Pal.pop : p.border, width: selected ? 2 : 1),
          ),
          child: Column(children: [
            ClipRRect(
              borderRadius: BorderRadius.circular(3),
              child: Column(children: [
                Row(children: [sw(pal.bg), sw(pal.surface)]),
                Row(children: [sw(pal.input), sw(Pal.pop)]),
              ]),
            ),
            const SizedBox(height: 8),
            Text(label,
                style: TextStyle(
                    color: p.text, fontWeight: FontWeight.w700)),
          ]),
        ),
      ),
    );
  }
}
