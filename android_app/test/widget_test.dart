import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:reqscope_mobile/core.dart';
import 'package:reqscope_mobile/gemini_rules.dart';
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
        case 'mockLocationStatus':
          return {
            'state': 'stopped',
            'running': false,
            'hasLocationPermission': true,
            'isMockAppSelected': true,
            'lat': -6.191240,
            'lng': 106.872110,
            'altitude': 15.0,
          };
        case 'getCurrentLocation':
          return {
            'lat': -6.191240,
            'lng': 106.872110,
            'hasAltitude': true,
            'altitude': 42.5,
            'accuracy': 4.0,
            'provider': 'gps',
          };
        case 'startMockLocation':
        case 'stopMockLocation':
        case 'updateMockLocation':
          return true;
        case 'setRules':
          final raw = (call.arguments as Map)['json'] as String;
          storedRules = RuleModel.encodeList(RuleModel.parseJson(raw));
          return 0;
        case 'exportRulesFile':
          return (call.arguments as Map)['fileName'] as String? ?? 'we-http-rules.htkrules';
        case 'setLocationOverride':
          return 0;
        case 'getLocationOverride':
          return '{}';
        case 'reverseGeocode':
          return {
            'featureName': 'Kantor BPKP',
            'locality': 'Kecamatan Matraman',
            'subLocality': 'Utan Kayu Utara',
            'subAdminArea': 'Kota Jakarta Timur',
            'adminArea': 'Daerah Khusus Ibukota Jakarta',
            'thoroughfare': 'Jl. Pramuka No. 33',
            'addressLine': 'Jl. Pramuka No. 33, Utan Kayu Utara, Kec. Matraman, Kota Jakarta Timur, DKI Jakarta',
          };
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

  testWidgets('location tab renders full map, altitude modes, layers, and start/stop',
      (t) async {
    final core = Core();
    await core.boot();
    await t.pumpWidget(CoreScope(core: core, child: const ReqScopeApp()));
    await t.tap(find.text('Location'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));

    // Open floating layer picker & switch to Hybrid
    await t.tap(find.byIcon(Icons.layers_outlined));
    await t.pump();
    expect(find.text('Road'), findsOneWidget);
    expect(find.text('Sat'), findsOneWidget);
    expect(find.text('Hybrid'), findsOneWidget);
    await t.tap(find.text('Hybrid'));
    await t.pump();
    expect(core.mapLayer, 'hybrid');

    // Altitude modes & live info
    expect(find.text('Altitude'), findsOneWidget);
    expect(find.text('Otomatis'), findsWidgets);
    expect(find.text('GPS Asli'), findsOneWidget);
    expect(find.text('Manual'), findsOneWidget);

    await t.tap(find.text('GPS Asli'));
    await t.pump();
    expect(core.mockAltitudeMode, 'real');
    expect(core.mockAltitude, 42.5);
    expect(find.text('42.5 m'), findsOneWidget);

    await t.tap(find.text('Manual'));
    await t.pump();
    expect(core.mockAltitudeMode, 'manual');
    await t.tap(find.text('+5'));
    await t.pump();
    expect(core.mockAltitude, 20.0);

    // Drag bottom sheet up to expanded snap size and wait for snap animation
    await t.drag(find.text('Altitude'), const Offset(0, -350));
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    await t.scrollUntilVisible(
      find.text('Mock via API Proxy'),
      150,
      scrollable: find.byType(Scrollable).last,
    );
    expect(find.text('Mock via API Proxy'), findsOneWidget);

    // Toggle API Proxy Location Override ON (no Developer Mode required)
    await t.tap(find.byType(Switch).first);
    await t.pump();
    await t.pump(const Duration(milliseconds: 50));
    expect(core.apiLocEnabled, isTrue);
    expect(core.apiLocPoiMode, 'auto');
    expect(core.apiLocPoi, 'Kecamatan Matraman');
    expect(core.apiLocPlace, 'Kantor BPKP');
    expect(core.apiLocCity, 'Kota Jakarta Timur');
    expect(core.apiLocProvince, 'Daerah Khusus Ibukota Jakarta');
    expect(core.apiLocAddress, contains('Jl. Pramuka No. 33'));
    expect(core.apiLocSource, 'Geocoder');

    await core.setMockCoords(1.1301, 104.0529,
        placeName: 'Kantor Wali Kota Batam');
    await t.pump();
    expect(core.apiLocPlace, 'Kantor Wali Kota Batam');

    await t.scrollUntilVisible(
      find.text('Start Mock Location'),
      200,
      scrollable: find.byType(Scrollable).last,
    );
    await t.pump();
    expect(find.text('Start Mock Location'), findsOneWidget);

    await t.tap(find.text('Start Mock Location'));
    await t.pump();
    expect(core.mockLocRunning, isTrue);
    expect(find.text('Stop Mock Location'), findsOneWidget);

    await t.tap(find.text('Stop Mock Location'));
    await t.pump();
    expect(core.mockLocRunning, isFalse);

    core.dispose();
  });

  test('htkrules export round-trip and Gemini reply parser', () {
    final original = [
      RuleModel(
        id: 1,
        enabled: true,
        title: 'Mock Profile',
        method: 'POST',
        kind: MatchKind.urlRegex,
        pattern: r'https://api\.example\.com/v1/profile.*',
        conditions: [
          RuleCondition(type: 'JsonBody', json: '{"user":"alice"}'),
          RuleCondition(type: 'Header', name: 'X-Env', value: 'prod'),
        ],
        action: RuleAction(
          type: 'Transform',
          reqJsonPatch: '[{"op":"replace","path":"/ok","value":true}]',
          respStatus: 201,
        ),
      ),
      RuleModel(
        id: 2,
        enabled: false,
        title: 'Block Analytics',
        method: 'ANY',
        kind: MatchKind.hostIs,
        pattern: 'analytics.example.com',
        action: RuleAction(type: 'Close'),
      ),
    ];

    final htk = RuleModel.encodeHtkRules(original);
    final decoded = jsonDecode(htk) as Map<String, dynamic>;
    expect(decoded['items'], isA<List>());
    final parsed = RuleModel.parseJson(htk);
    expect(parsed.length, 2);
    expect(parsed[0].title, 'Mock Profile');
    expect(parsed[0].method, 'POST');
    expect(parsed[0].action.type, 'Transform');
    expect(parsed[0].action.respStatus, 201);
    expect(parsed[1].enabled, isFalse);
    expect(parsed[1].action.type, 'Close');

    const reply = '''
Berikut rule yang saya buatkan untuk mock endpoint user:
```json
{
  "enabled": true,
  "title": "Mock User API",
  "method": "GET",
  "kind": "UrlContains",
  "pattern": "/api/user",
  "action": {
    "Respond": {
      "status": 200,
      "headers": "Content-Type: application/json",
      "body": "{\\"name\\":\\"Budi\\"}"
    }
  }
}
```
''';
    final (text, suggested) = GeminiRuleClient.parseReply(reply);
    expect(text, contains('mock endpoint user'));
    expect(suggested.length, 1);
    expect(suggested.first.title, 'Mock User API');
    expect(suggested.first.action.type, 'Respond');
    expect(suggested.first.action.status, 200);
  });
}
