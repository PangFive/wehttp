import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:reqscope_mobile/core.dart';
import 'package:reqscope_mobile/main.dart';
import 'package:reqscope_mobile/rules.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const ch = MethodChannel('reqscope/core');

  final events = [
    {
      'id': 1, 'ts': 1, 'method': 'GET', 'scheme': 'https',
      'host': 'map.bpkp.go.id', 'port': 443, 'path': '/api/v6/presensi',
      'status': 200, 'durationMs': 431, 'reqBytes': 0, 'respBytes': 801,
      'mime': 'application/json', 'app': null, 'state': 'done',
      'error': null, 'tlsFailed': false
    },
    {
      'id': 2, 'ts': 2, 'method': 'CONNECT', 'scheme': 'https',
      'host': 'instagram.com', 'port': 443, 'path': '',
      'status': null, 'durationMs': null, 'reqBytes': 0, 'respBytes': 0,
      'mime': null, 'app': null, 'state': 'tls_failed',
      'error': 'received fatal alert: CertificateUnknown', 'tlsFailed': true
    },
    {
      'id': 3, 'ts': 3, 'method': 'POST', 'scheme': 'https',
      'host': 'map.bpkp.go.id', 'port': 443, 'path': '/api/v1/firebase/create_log',
      'status': null, 'durationMs': 1, 'reqBytes': 42, 'respBytes': 0,
      'mime': null, 'app': null, 'state': 'error',
      'error': 'Connection closed on purpose by a mock rule', 'tlsFailed': false
    },
  ];

  setUp(() {
    SharedPreferences.setMockInitialValues({});
    var served = false;
    var storedRules = '[]';
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(ch, (call) async {
      switch (call.method) {
        case 'pollEvents':
          if (served) return '[]';
          served = true;
          return jsonEncode(events);
        case 'stats':
          return jsonEncode({'running': true, 'tun': false, 'port': 8000,
            'count': 2, 'bytesUp': 2048, 'bytesDown': 4096});
        case 'vpnState':
          return 'disconnected';
        case 'setRules':
          final raw = (call.arguments as Map)['json'] as String;
          storedRules = RuleModel.encodeList(RuleModel.parseJson(raw));
          return 0;
        case 'getRules':
          return storedRules;
        case 'getExchange':
          final id = (call.arguments as Map)['id'];
          if (id == 3) {
            return jsonEncode({
              'request': {
                'headers': {'host': 'map.bpkp.go.id', 'content-type': 'application/json'},
                'body': '{"source":"talsec","is_testing":false}'
              },
              'response': null
            });
          }
          return jsonEncode({
            'request': {'headers': {'host': 'map.bpkp.go.id'}},
            'response': {'headers': [['content-type', 'application/json']],
              'body': '{"ok":true}'}
          });
        default:
          return 0;
      }
    });
  });

  testWidgets('traffic list renders normal and TLS-failed rows', (t) async {
    final core = Core();
    await core.boot();
    await t.pumpWidget(CoreScope(core: core, child: const ReqScopeApp()));
    await t.pump(const Duration(milliseconds: 600));
    await t.pump();

    expect(find.text('We HTTP'), findsOneWidget);
    expect(find.text('Start intercepting'), findsOneWidget);

    await t.tap(find.text('View'));
    await t.pumpAndSettle();
    expect(find.text('/api/v6/presensi'), findsOneWidget);
    expect(find.text('/api/v1/firebase/create_log'), findsOneWidget);
    expect(find.text('Certificate rejected for connection to instagram.com'),
        findsOneWidget);

    await t.tap(find.text('/api/v6/presensi'));
    await t.pumpAndSettle();
    expect(find.text('RESPONSE BODY'), findsOneWidget);

    await t.pageBack();
    await t.pumpAndSettle();
    await t.tap(find.text('/api/v1/firebase/create_log'));
    await t.pumpAndSettle();
    expect(find.text('CLOSED'), findsOneWidget);
    expect(find.text('Connection close'), findsOneWidget);
    expect(find.text('E_RULE_CLOSE: Connection closed on purpose by a mock rule'),
        findsOneWidget);
    expect(find.text('REQUEST BODY'), findsOneWidget);

    await t.pageBack();
    await t.pumpAndSettle();
    await t.tap(find.text('Certificate rejected for connection to instagram.com'));
    await t.pumpAndSettle();
    expect(find.text('FAILED HTTPS REQUEST'), findsOneWidget);
    expect(find.text('SOLUTIONS'), findsOneWidget);

    core.dispose();
  });

  testWidgets('theme switch to light', (t) async {
    final core = Core();
    await core.boot();
    await t.pumpWidget(CoreScope(core: core, child: const ReqScopeApp()));
    await t.tap(find.text('Settings'));
    await t.pumpAndSettle();
    await t.tap(find.text('Light'));
    await t.pumpAndSettle();
    expect(core.darkTheme, isFalse);
    final ctx = t.element(find.text('THEME'));
    expect(Theme.of(ctx).brightness, Brightness.light);
    core.dispose();
  });

  testWidgets('modify page parses .htkrules, toggles on/off, and edits rules',
      (t) async {
    final core = Core();
    await core.boot();
    await core.setRules(jsonEncode({
      'id': 'root',
      'items': [
        {
          'id': 'r1',
          'type': 'http',
          'title': 'Poppy - Android',
          'activated': true,
          'matchers': [
            {'method': 1, 'type': 'method', 'uiType': 'POST'},
            {
              'type': 'regex-path',
              'regexSource': r'https:\/\/map.bpkp.go.id\/api\/v6\/presensi?.*',
              'regexFlags': ''
            },
            {
              'body': {'niplama': '740004251'},
              'type': 'json-body-matching'
            },
          ],
          'steps': [
            {
              'uiType': 'req-res-transformer',
              'transformRequest': {
                'patchJsonBody': [
                  {'op': 'replace', 'path': '/is_fake_gps', 'value': false}
                ]
              },
              'transformResponse': {'replaceStatus': 201}
            }
          ]
        }
      ]
    }));

    await t.pumpWidget(CoreScope(core: core, child: const ReqScopeApp()));
    await t.tap(find.text('Modify'));
    await t.pumpAndSettle();

    expect(find.text('Poppy - Android'), findsOneWidget);
    expect(find.text('RULES (1 active / 1 total)'), findsOneWidget);

    // Toggle rule OFF
    await t.tap(find.byType(Switch).first);
    await t.pumpAndSettle();
    expect(core.rules.first.enabled, isFalse);
    expect(find.text('RULES (0 active / 1 total)'), findsOneWidget);

    // Tap rule card to open visual editor and save
    await t.tap(find.text('Poppy - Android'));
    await t.pumpAndSettle();
    expect(find.text('Edit rule'), findsOneWidget);
    expect(find.text('WHEN'), findsOneWidget);
    final editorScroll = find.descendant(
      of: find.byType(ListView).last,
      matching: find.byType(Scrollable),
    ).first;
    await t.scrollUntilVisible(
      find.text('THEN'),
      200,
      scrollable: editorScroll,
    );
    expect(find.text('THEN'), findsOneWidget);

    await t.tap(find.text('Save'));
    await t.pumpAndSettle();
    expect(find.text('Transform & Mock HTTP'), findsOneWidget);

    core.dispose();
  });
}
