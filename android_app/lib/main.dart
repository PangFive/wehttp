import 'package:flutter/material.dart';

import 'core.dart';
import 'pages/intercept.dart';
import 'pages/location.dart';
import 'pages/modify.dart';
import 'pages/settings.dart';
import 'pages/view.dart';
import 'theme.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  final core = Core();
  core.boot();
  runApp(CoreScope(core: core, child: const ReqScopeApp()));
}

class CoreScope extends InheritedNotifier<Core> {
  const CoreScope({super.key, required Core core, required super.child})
      : super(notifier: core);
  static Core of(BuildContext c) =>
      c.dependOnInheritedWidgetOfExactType<CoreScope>()!.notifier!;
}

class ReqScopeApp extends StatelessWidget {
  const ReqScopeApp({super.key});

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    return MaterialApp(
      title: 'We HTTP',
      debugShowCheckedModeBanner: false,
      theme: Pal.lightPal.toTheme(),
      darkTheme: Pal.darkPal.toTheme(),
      themeMode: core.darkTheme ? ThemeMode.dark : ThemeMode.light,
      home: const Shell(),
    );
  }
}

class Shell extends StatefulWidget {
  const Shell({super.key});
  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> {
  int _tab = 0;

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final pages = [
      InterceptPage(onOpenTraffic: () => setState(() => _tab = 1)),
      const ViewPage(),
      const ModifyPage(),
      const LocationPage(),
      const SettingsPage(),
    ];
    return Scaffold(
      body: SafeArea(child: IndexedStack(index: _tab, children: pages)),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tab,
        height: 64,
        onDestinationSelected: (i) => setState(() => _tab = i),
        destinations: [
          const NavigationDestination(
              icon: Icon(Icons.power_settings_new), label: 'Intercept'),
          NavigationDestination(
              icon: Badge(
                isLabelVisible: core.exchanges.isNotEmpty,
                label: Text(core.exchanges.length > 999
                    ? '999+'
                    : '${core.exchanges.length}'),
                backgroundColor: Pal.pop,
                child: const Icon(Icons.list_alt),
              ),
              label: 'View'),
          const NavigationDestination(
              icon: Icon(Icons.tune), label: 'Modify'),
          NavigationDestination(
              icon: Badge(
                isLabelVisible: core.mockLocRunning,
                backgroundColor: Pal.green,
                smallSize: 8,
                child: const Icon(Icons.location_on_outlined),
              ),
              label: 'Location'),
          const NavigationDestination(
              icon: Icon(Icons.settings_outlined), label: 'Settings'),
        ],
      ),
    );
  }
}
