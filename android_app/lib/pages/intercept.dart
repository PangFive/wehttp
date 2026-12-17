import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../core.dart';
import '../main.dart';
import '../theme.dart';
import '../widgets.dart';
import 'apps.dart';

class InterceptPage extends StatefulWidget {
  final VoidCallback onOpenTraffic;
  const InterceptPage({super.key, required this.onOpenTraffic});

  @override
  State<InterceptPage> createState() => _InterceptPageState();
}

class _InterceptPageState extends State<InterceptPage>
    with SingleTickerProviderStateMixin {
  late final AnimationController _anim;

  @override
  void initState() {
    super.initState();
    _anim = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 2400),
    );
  }

  @override
  void dispose() {
    _anim.dispose();
    super.dispose();
  }

  void _syncAnim(bool active) {
    if (active) {
      if (!_anim.isAnimating) _anim.repeat();
    } else {
      if (_anim.isAnimating) {
        _anim.stop();
        _anim.value = 0;
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);
    final on = core.vpnOn;
    final busy = core.vpnBusy;
    final failed = core.exchanges.where((e) => e.failed).length;

    _syncAnim(on || busy);

    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 18, 16, 28),
      children: [
        Row(children: [
          const LogoMark(),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'We HTTP',
                  style: TextStyle(
                    fontSize: 25,
                    fontWeight: FontWeight.w800,
                    color: p.text,
                    letterSpacing: -0.5,
                    height: 1.1,
                  ),
                ),
                const SizedBox(height: 2),
                Text(
                  'HTTP(S) proxy & traffic rewriter',
                  style: TextStyle(color: p.muted, fontSize: 12.5),
                ),
              ],
            ),
          ),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
            decoration: BoxDecoration(
              color: p.surface,
              borderRadius: BorderRadius.circular(10),
              border: Border.all(
                color: on ? Pal.green.withValues(alpha: 0.45) : p.border,
              ),
            ),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              StatusDot(
                color: on
                    ? Pal.green
                    : busy
                        ? Pal.warn
                        : p.muted,
              ),
              const SizedBox(width: 6),
              Text(
                '127.0.0.1:${core.proxyPort}',
                style: mono.copyWith(color: p.text, fontSize: 11.5),
              ),
            ]),
          ),
        ]),
        const SizedBox(height: 18),

        AnimatedContainer(
          duration: const Duration(milliseconds: 350),
          curve: Curves.easeOutCubic,
          decoration: BoxDecoration(
            color: p.surface,
            borderRadius: BorderRadius.circular(20),
            border: Border.all(
              color: on
                  ? Pal.green.withValues(alpha: 0.55)
                  : busy
                      ? Pal.warn.withValues(alpha: 0.55)
                      : p.border,
              width: on ? 1.4 : 1,
            ),
            gradient: LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: on
                  ? [
                      Pal.green.withValues(alpha: 0.12),
                      p.surface,
                      p.surface,
                    ]
                  : busy
                      ? [
                          Pal.warn.withValues(alpha: 0.10),
                          p.surface,
                          p.surface,
                        ]
                      : [
                          Pal.pop.withValues(alpha: 0.06),
                          p.surface,
                          p.surface,
                        ],
            ),
            boxShadow: [
              BoxShadow(
                color: (on ? Pal.green : Colors.black)
                    .withValues(alpha: on ? 0.16 : 0.25),
                blurRadius: on ? 22 : 14,
                offset: const Offset(0, 6),
              ),
            ],
          ),
          padding: const EdgeInsets.fromLTRB(16, 18, 16, 16),
          child: Column(
            children: [
              Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Container(
                    padding:
                        const EdgeInsets.symmetric(horizontal: 11, vertical: 5),
                    decoration: BoxDecoration(
                      color: (on
                              ? Pal.green
                              : busy
                                  ? Pal.warn
                                  : p.muted)
                          .withValues(alpha: 0.14),
                      borderRadius: BorderRadius.circular(20),
                      border: Border.all(
                        color: (on
                                ? Pal.green
                                : busy
                                    ? Pal.warn
                                    : p.muted)
                            .withValues(alpha: 0.45),
                      ),
                    ),
                    child: Row(mainAxisSize: MainAxisSize.min, children: [
                      if (on)
                        _LiveSignalBars(animation: _anim, color: Pal.green)
                      else
                        StatusDot(
                          color: busy ? Pal.warn : p.muted,
                        ),
                      const SizedBox(width: 7),
                      Text(
                        on
                            ? 'INTERCEPTING · LIVE'
                            : busy
                                ? 'CONNECTING…'
                                : 'NOT INTERCEPTING',
                        style: TextStyle(
                          color: on
                              ? Pal.green
                              : busy
                                  ? Pal.warn
                                  : p.muted,
                          fontWeight: FontWeight.w800,
                          fontSize: 11,
                          letterSpacing: 0.9,
                        ),
                      ),
                    ]),
                  ),
                ],
              ),
              const SizedBox(height: 16),

              _PowerOrb(
                animation: _anim,
                on: on,
                busy: busy,
                onTap: busy ? null : core.toggleVpn,
              ),
              const SizedBox(height: 14),

              Text(
                on
                    ? (core.allApps
                        ? 'Capturing all device traffic'
                        : 'Capturing selected app traffic')
                    : 'Tap to start intercepting',
                textAlign: TextAlign.center,
                style: TextStyle(
                  color: p.text,
                  fontSize: 17,
                  fontWeight: FontWeight.w800,
                  letterSpacing: -0.2,
                ),
              ),
              const SizedBox(height: 4),
              Text(
                on
                    ? 'Local VPN active · HTTPS decrypted for trusted apps'
                    : 'Starts a local VPN. Apps keep working normally.',
                textAlign: TextAlign.center,
                style: TextStyle(color: p.muted, fontSize: 12.5, height: 1.35),
              ),
              const SizedBox(height: 16),

              _ScopePicker(core: core),
              const SizedBox(height: 14),

              SizedBox(
                width: double.infinity,
                height: 48,
                child: FilledButton.icon(
                  style: FilledButton.styleFrom(
                    backgroundColor: on ? Pal.red : Pal.pop,
                    foregroundColor: Colors.white,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(14),
                    ),
                  ),
                  onPressed: busy ? null : core.toggleVpn,
                  icon: busy
                      ? const SizedBox(
                          width: 17,
                          height: 17,
                          child: CircularProgressIndicator(
                              strokeWidth: 2, color: Colors.white))
                      : Icon(
                          on ? Icons.stop_rounded : Icons.play_arrow_rounded,
                          size: 21),
                  label: Text(
                    on ? 'Stop intercepting' : 'Start intercepting',
                    style: const TextStyle(
                        fontSize: 15, fontWeight: FontWeight.w800),
                  ),
                ),
              ),
              if (core.lastError != null) ...[
                const SizedBox(height: 10),
                Container(
                  width: double.infinity,
                  padding:
                      const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                  decoration: BoxDecoration(
                    color: Pal.red.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(color: Pal.red.withValues(alpha: 0.45)),
                  ),
                  child: Text(core.lastError!,
                      style: const TextStyle(color: Pal.red, fontSize: 12.5)),
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 14),

        Row(children: [
          Expanded(
            child: _ModernStatCard(
              icon: Icons.swap_vert_rounded,
              iconColor: Pal.lightBlue,
              label: 'Requests',
              value: '${core.exchanges.length}',
              activeGlow: on && core.exchanges.isNotEmpty,
              onTap: widget.onOpenTraffic,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: _ModernStatCard(
              icon: Icons.gpp_maybe_outlined,
              iconColor: failed > 0 ? Pal.red : p.muted,
              label: 'TLS failures',
              value: '$failed',
              valueColor: failed > 0 ? Pal.red : null,
              onTap: widget.onOpenTraffic,
            ),
          ),
        ]),
        const SizedBox(height: 10),
        Row(children: [
          Expanded(
            child: _ModernStatCard(
              icon: Icons.arrow_upward_rounded,
              iconColor: Pal.pop,
              label: 'Uploaded',
              value: fmtBytes(core.stats.bytesUp),
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: _ModernStatCard(
              icon: Icons.arrow_downward_rounded,
              iconColor: Pal.green,
              label: 'Downloaded',
              value: fmtBytes(core.stats.bytesDown),
            ),
          ),
        ]),
        const SizedBox(height: 20),

        const SectionLabel('SETUP'),
        const SizedBox(height: 8),
        Container(
          decoration: BoxDecoration(
            color: p.surface,
            borderRadius: BorderRadius.circular(16),
            border: Border.all(color: p.border),
          ),
          clipBehavior: Clip.antiAlias,
          child: Column(children: [
            SetupRow(
              icon: Icons.verified_user_outlined,
              title: 'Install the We HTTP CA',
              subtitle:
                  'Saves we-http-ca.crt to Downloads, then opens Settings › Security › Install certificate › CA certificate.',
              onTap: () async {
                final path = await core.installCa();
                if (context.mounted && path != null) {
                  ScaffoldMessenger.of(context)
                      .showSnackBar(SnackBar(content: Text('Saved to $path')));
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

class _PowerOrb extends StatelessWidget {
  final Animation<double> animation;
  final bool on;
  final bool busy;
  final VoidCallback? onTap;
  const _PowerOrb({
    required this.animation,
    required this.on,
    required this.busy,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final accent = on
        ? Pal.green
        : busy
            ? Pal.warn
            : Pal.pop;

    return GestureDetector(
      onTap: onTap,
      child: SizedBox(
        width: 136,
        height: 136,
        child: AnimatedBuilder(
          animation: animation,
          builder: (context, child) {
            return CustomPaint(
              painter: _RadarOrbPainter(
                progress: animation.value,
                active: on,
                busy: busy,
                accent: accent,
                ringBase: p.border,
              ),
              child: Center(child: child),
            );
          },
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 300),
            width: 78,
            height: 78,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              gradient: LinearGradient(
                begin: Alignment.topLeft,
                end: Alignment.bottomRight,
                colors: on
                    ? [const Color(0xFF39C971), const Color(0xFF1F8F4E)]
                    : busy
                        ? [const Color(0xFFF3BA44), const Color(0xFFD28B18)]
                        : [const Color(0xFFEB5736), Pal.pop],
              ),
              boxShadow: [
                BoxShadow(
                  color: accent.withValues(alpha: on ? 0.45 : 0.30),
                  blurRadius: on ? 22 : 14,
                  spreadRadius: on ? 2 : 0,
                  offset: const Offset(0, 4),
                ),
              ],
            ),
            child: busy
                ? const Center(
                    child: SizedBox(
                      width: 28,
                      height: 28,
                      child: CircularProgressIndicator(
                        strokeWidth: 2.8,
                        color: Colors.white,
                      ),
                    ),
                  )
                : Icon(
                    on ? Icons.radar_rounded : Icons.power_settings_new_rounded,
                    color: Colors.white,
                    size: 36,
                  ),
          ),
        ),
      ),
    );
  }
}

class _RadarOrbPainter extends CustomPainter {
  final double progress;
  final bool active;
  final bool busy;
  final Color accent;
  final Color ringBase;

  _RadarOrbPainter({
    required this.progress,
    required this.active,
    required this.busy,
    required this.accent,
    required this.ringBase,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2, size.height / 2);
    final maxR = size.width / 2;

    if (active) {
      for (int i = 0; i < 3; i++) {
        final t = (progress + i / 3.0) % 1.0;
        final radius = 38.0 + (maxR - 38.0) * t;
        final opacity = (1.0 - t).clamp(0.0, 1.0);
        final paint = Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.0 * (1.0 - t * 0.5)
          ..color = accent.withValues(alpha: opacity * 0.55);
        canvas.drawCircle(center, radius, paint);
      }

      final arcRect = Rect.fromCircle(center: center, radius: 46);
      final sweepPaint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.6
        ..strokeCap = StrokeCap.round
        ..shader = SweepGradient(
          startAngle: 0,
          endAngle: math.pi * 2,
          colors: [
            accent.withValues(alpha: 0.0),
            accent.withValues(alpha: 0.9),
          ],
          transform: GradientRotation(progress * math.pi * 2),
        ).createShader(arcRect);
      canvas.drawArc(
          arcRect, progress * math.pi * 2, math.pi * 1.15, false, sweepPaint);
    } else if (busy) {
      final arcRect = Rect.fromCircle(center: center, radius: 48);
      final paint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.5
        ..strokeCap = StrokeCap.round
        ..color = accent.withValues(alpha: 0.75);
      canvas.drawArc(
          arcRect, progress * math.pi * 2, math.pi * 0.9, false, paint);
    } else {
      final p1 = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.2
        ..color = ringBase.withValues(alpha: 0.8);
      final p2 = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.0
        ..color = ringBase.withValues(alpha: 0.4);
      canvas.drawCircle(center, 48, p1);
      canvas.drawCircle(center, 60, p2);
    }
  }

  @override
  bool shouldRepaint(covariant _RadarOrbPainter oldDelegate) =>
      oldDelegate.progress != progress ||
      oldDelegate.active != active ||
      oldDelegate.busy != busy ||
      oldDelegate.accent != accent;
}

class _LiveSignalBars extends StatelessWidget {
  final Animation<double> animation;
  final Color color;
  const _LiveSignalBars({required this.animation, required this.color});

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: animation,
      builder: (context, _) {
        final t = animation.value * math.pi * 2;
        final h1 = 4 + 6 * (0.5 + 0.5 * math.sin(t));
        final h2 = 4 + 7 * (0.5 + 0.5 * math.sin(t + 2.1));
        final h3 = 4 + 5 * (0.5 + 0.5 * math.sin(t + 4.2));
        return SizedBox(
          height: 12,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              _bar(h1),
              const SizedBox(width: 2),
              _bar(h2),
              const SizedBox(width: 2),
              _bar(h3),
            ],
          ),
        );
      },
    );
  }

  Widget _bar(double h) => Container(
        width: 2.5,
        height: h,
        decoration: BoxDecoration(
          color: color,
          borderRadius: BorderRadius.circular(2),
        ),
      );
}

class _ModernStatCard extends StatelessWidget {
  final IconData icon;
  final Color iconColor;
  final String label;
  final String value;
  final Color? valueColor;
  final bool activeGlow;
  final VoidCallback? onTap;

  const _ModernStatCard({
    required this.icon,
    required this.iconColor,
    required this.label,
    required this.value,
    this.valueColor,
    this.activeGlow = false,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return Material(
      color: p.surface,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(14),
        child: Container(
          padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: activeGlow
                  ? Pal.lightBlue.withValues(alpha: 0.45)
                  : p.border,
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(children: [
                Container(
                  width: 26,
                  height: 26,
                  decoration: BoxDecoration(
                    color: iconColor.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(8),
                  ),
                  child: Icon(icon, size: 15, color: iconColor),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    label.toUpperCase(),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: p.muted,
                      fontSize: 10.5,
                      fontWeight: FontWeight.w700,
                      letterSpacing: 0.7,
                    ),
                  ),
                ),
              ]),
              const SizedBox(height: 10),
              Text(
                value,
                style: TextStyle(
                  color: valueColor ?? p.text,
                  fontSize: 22,
                  fontWeight: FontWeight.w800,
                  letterSpacing: -0.3,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ScopePicker extends StatelessWidget {
  final Core core;
  const _ScopePicker({required this.core});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    if (core.installedApps == null) core.loadApps();
    final sel = core.selectedApps.toList()
      ..sort((a, b) =>
          a == bpkpPackage ? -1 : (b == bpkpPackage ? 1 : a.compareTo(b)));

    void openPicker() => Navigator.of(context)
        .push(MaterialPageRoute(builder: (_) => const AppPickerPage()));

    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Container(
        padding: const EdgeInsets.all(4),
        decoration: BoxDecoration(
          color: p.lowlight,
          borderRadius: BorderRadius.circular(12),
          border: Border.all(color: p.border),
        ),
        child: Row(children: [
          _ScopeTab(
            icon: Icons.apps_outlined,
            label: 'Selected apps',
            selected: !core.allApps,
            onTap: () => core.setScope(all: false),
          ),
          const SizedBox(width: 4),
          _ScopeTab(
            icon: Icons.public,
            label: 'All apps',
            selected: core.allApps,
            onTap: () => core.setScope(all: true),
          ),
        ]),
      ),
      if (!core.allApps) ...[
        const SizedBox(height: 10),
        Material(
          color: p.lowlight,
          borderRadius: BorderRadius.circular(12),
          child: InkWell(
            borderRadius: BorderRadius.circular(12),
            onTap: openPicker,
            child: Container(
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(12),
                border: Border.all(color: p.border),
              ),
              padding: const EdgeInsets.fromLTRB(12, 10, 8, 10),
              child: Row(children: [
                Expanded(
                  child: sel.isEmpty
                      ? Text('No apps chosen, all apps will be intercepted',
                          style: TextStyle(color: p.muted, fontSize: 13))
                      : Wrap(spacing: 8, runSpacing: 6, children: [
                          for (final pkg in sel.take(6))
                            _AppChip(core: core, pkg: pkg),
                          if (sel.length > 6)
                            Text('+${sel.length - 6} more',
                                style: TextStyle(color: p.muted, fontSize: 13)),
                        ]),
                ),
                const Text('Choose',
                    style: TextStyle(
                        color: Pal.lightBlue,
                        fontWeight: FontWeight.w700,
                        fontSize: 13)),
                const Icon(Icons.chevron_right, color: Pal.lightBlue, size: 20),
              ]),
            ),
          ),
        ),
      ],
    ]);
  }
}

class _ScopeTab extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback onTap;
  const _ScopeTab({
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
        borderRadius: BorderRadius.circular(9),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 180),
          padding: const EdgeInsets.symmetric(vertical: 9, horizontal: 10),
          decoration: BoxDecoration(
            color: selected ? Pal.pop.withValues(alpha: 0.18) : Colors.transparent,
            borderRadius: BorderRadius.circular(9),
            border: Border.all(
              color: selected ? Pal.pop.withValues(alpha: 0.45) : Colors.transparent,
            ),
          ),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 17, color: selected ? Pal.pop : p.muted),
              const SizedBox(width: 6),
              Text(
                label,
                style: TextStyle(
                  color: selected ? Pal.pop : p.muted,
                  fontSize: 13,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ],
          ),
        ),
      ),
    );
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
        ClipRRect(
          borderRadius: BorderRadius.circular(4),
          child: Image.memory(info!.icon!, width: 20, height: 20),
        )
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
