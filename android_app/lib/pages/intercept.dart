import 'package:flutter/material.dart';

import '../core.dart';
import '../main.dart';
import '../theme.dart';
import '../widgets.dart';
import 'apps.dart';

class InterceptPage extends StatelessWidget {
  final VoidCallback onOpenTraffic;
  const InterceptPage({super.key, required this.onOpenTraffic});

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);
    final on = core.vpnOn;
    final busy = core.vpnBusy;
    final failed = core.exchanges.where((e) => e.failed).length;

    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 20, 16, 24),
      children: [
        Row(children: [
          const LogoMark(),
          const SizedBox(width: 12),
          Expanded(
            child: Text('We HTTP',
                style: TextStyle(
                    fontSize: 28,
                    fontWeight: FontWeight.w800,
                    color: p.text,
                    letterSpacing: -0.5)),
          ),
        ]),
        const SizedBox(height: 4),
        Text('Capture, inspect and rewrite HTTP(S) from every app on this phone.',
            style: TextStyle(color: p.muted, fontSize: 14)),
        const SizedBox(height: 20),

        // Main VPN card
        Panel(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(children: [
                StatusDot(
                    color: on
                        ? Pal.green
                        : busy
                            ? Pal.warn
                            : p.muted),
                const SizedBox(width: 8),
                Text(
                    on
                        ? 'INTERCEPTING'
                        : busy
                            ? 'CONNECTING…'
                            : 'NOT INTERCEPTING',
                    style: TextStyle(
                        color: p.muted,
                        fontWeight: FontWeight.w700,
                        fontSize: 12,
                        letterSpacing: 1)),
                const Spacer(),
                Text('127.0.0.1:${core.proxyPort}',
                    style: mono.copyWith(color: p.muted)),
              ]),
              const SizedBox(height: 14),
              Text(on ? 'All device traffic flows through We HTTP' : 'Android device (this phone)',
                  style: TextStyle(
                      color: p.text,
                      fontSize: 18,
                      fontWeight: FontWeight.w700)),
              const SizedBox(height: 6),
              Text(
                  'Starts a local VPN. Apps keep working normally; HTTPS is decrypted for apps that trust the We HTTP CA.',
                  style: TextStyle(color: p.muted, fontSize: 13.5, height: 1.4)),
              const SizedBox(height: 16),
              _ScopePicker(core: core),
              const SizedBox(height: 16),
              SizedBox(
                width: double.infinity,
                height: 50,
                child: FilledButton.icon(
                  style: FilledButton.styleFrom(
                      backgroundColor: on ? Pal.red : Pal.pop),
                  onPressed: busy ? null : core.toggleVpn,
                  icon: busy
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(
                              strokeWidth: 2, color: Colors.white))
                      : Icon(on ? Icons.stop_rounded : Icons.play_arrow_rounded),
                  label: Text(on ? 'Stop intercepting' : 'Start intercepting',
                      style: const TextStyle(fontSize: 16)),
                ),
              ),
              if (core.lastError != null) ...[
                const SizedBox(height: 10),
                Text(core.lastError!,
                    style: const TextStyle(color: Pal.red, fontSize: 13)),
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),

        // Live stats
        Row(children: [
          Expanded(
              child: StatTile(
                  label: 'Requests',
                  value: '${core.exchanges.length}',
                  onTap: onOpenTraffic)),
          const SizedBox(width: 12),
          Expanded(
              child: StatTile(
                  label: 'TLS failures',
                  value: '$failed',
                  valueColor: failed > 0 ? Pal.red : null,
                  onTap: onOpenTraffic)),
        ]),
        const SizedBox(height: 12),
        Row(children: [
          Expanded(
              child: StatTile(
                  label: 'Uploaded', value: fmtBytes(core.stats.bytesUp))),
          const SizedBox(width: 12),
          Expanded(
              child: StatTile(
                  label: 'Downloaded',
                  value: fmtBytes(core.stats.bytesDown))),
        ]),
        const SizedBox(height: 20),

        SectionLabel('SETUP'),
        const SizedBox(height: 8),
        Panel(
          padding: EdgeInsets.zero,
          child: Column(children: [
            SetupRow(
              icon: Icons.verified_user_outlined,
              title: 'Install the We HTTP CA',
              subtitle:
                  'Saves we-http-ca.crt to Downloads, then opens Settings › Security › Install certificate › CA certificate.',
              onTap: () async {
                final path = await core.installCa();
                if (context.mounted && path != null) {
                  ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text('Saved to $path')));
                }
              },
            ),
            Divider(height: 1, color: p.border),
            const SetupRow(
              icon: Icons.info_outline,
              title: 'Why some apps still fail',
              subtitle:
                  'Apps targeting Android 7+ ignore user CAs unless they opt in. Those show as TLS failures. Rooted phones can move the CA to the system store.',
            ),
          ]),
        ),
      ],
    );
  }
}


/// "All apps" vs "Selected apps" for the VPN, with the chosen apps listed.
class _ScopePicker extends StatelessWidget {
  final Core core;
  const _ScopePicker({required this.core});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    if (core.installedApps == null) core.loadApps();
    final sel = core.selectedApps.toList()
      ..sort((a, b) => a == bpkpPackage ? -1 : (b == bpkpPackage ? 1 : a.compareTo(b)));

    void openPicker() => Navigator.of(context)
        .push(MaterialPageRoute(builder: (_) => const AppPickerPage()));

    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      SizedBox(
        width: double.infinity,
        child: SegmentedButton<bool>(
          showSelectedIcon: false,
          style: SegmentedButton.styleFrom(
            selectedBackgroundColor: Pal.pop.withValues(alpha: 0.18),
            selectedForegroundColor: Pal.pop,
            foregroundColor: p.muted,
            side: BorderSide(color: p.border),
            shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(4)),
          ),
          segments: const [
            ButtonSegment(
                value: false,
                icon: Icon(Icons.apps_outlined, size: 18),
                label: Text('Selected apps')),
            ButtonSegment(
                value: true,
                icon: Icon(Icons.public, size: 18),
                label: Text('All apps')),
          ],
          selected: {core.allApps},
          onSelectionChanged: (v) => core.setScope(all: v.first),
        ),
      ),
      if (!core.allApps) ...[
        const SizedBox(height: 10),
        Material(
          color: p.lowlight,
          borderRadius: BorderRadius.circular(4),
          child: InkWell(
            borderRadius: BorderRadius.circular(4),
            onTap: openPicker,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(12, 10, 8, 10),
              child: Row(children: [
                Expanded(
                  child: sel.isEmpty
                      ? Text('No apps chosen, all apps will be intercepted',
                          style: TextStyle(color: p.muted, fontSize: 13))
                      : Wrap(spacing: 8, runSpacing: 6, children: [
                          for (final pkg in sel.take(6)) _AppChip(core: core, pkg: pkg),
                          if (sel.length > 6)
                            Text('+${sel.length - 6} more',
                                style: TextStyle(color: p.muted, fontSize: 13)),
                        ]),
                ),
                Text('Choose', style: const TextStyle(color: Pal.lightBlue, fontWeight: FontWeight.w700)),
                const Icon(Icons.chevron_right, color: Pal.lightBlue),
              ]),
            ),
          ),
        ),
      ],
    ]);
  }
}

class _AppChip extends StatelessWidget {
  final Core core;
  final String pkg;
  const _AppChip({required this.core, required this.pkg});
  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final info = core.appInfo(pkg);
    final installed = core.installedApps == null || info != null;
    return Row(mainAxisSize: MainAxisSize.min, children: [
      if (info?.icon != null)
        Image.memory(info!.icon!, width: 20, height: 20)
      else
        Icon(Icons.android, size: 18, color: p.muted),
      const SizedBox(width: 6),
      Text(info?.label ?? (pkg == bpkpPackage ? 'Map Mobile BPKP' : pkg),
          style: TextStyle(
              color: installed ? p.text : p.muted,
              fontSize: 13,
              fontWeight: FontWeight.w600,
              decoration: installed ? null : TextDecoration.lineThrough)),
    ]);
  }
}
