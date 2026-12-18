import 'dart:convert';

const kHttpMethods = [
  'ANY',
  'GET',
  'POST',
  'PUT',
  'DELETE',
  'PATCH',
  'HEAD',
  'OPTIONS',
  'TRACE',
  'QUERY',
  'CONNECT',
];

enum MatchKind {
  anything('Anything', 'Any URL', ''),
  hostIs('HostIs', 'For a host', 'api.example.com'),
  urlExact('UrlExact', 'For a URL', 'https://example.com/page'),
  urlRegex('UrlRegex', 'For URLs matching', r'https://example.com/api/.*'),
  urlContains('UrlContains', 'URL contains', 'example.com/api'),
  pathStarts('PathStarts', 'Path starts with', '/api/');

  final String wire;
  final String label;
  final String hint;
  const MatchKind(this.wire, this.label, this.hint);

  static MatchKind fromWire(String? s) =>
      values.firstWhere((e) => e.wire == s, orElse: () => MatchKind.anything);
}

class RuleCondition {
  /// Header, Query, ExactQuery, ExactBody, BodyContains, BodyRegex,
  /// JsonBodyExact, JsonBody, Protocol, Port
  String type;
  String name;
  String value;
  String query;
  String text;
  String pattern;
  String json;
  bool https;
  int port;

  RuleCondition({
    required this.type,
    this.name = '',
    this.value = '',
    this.query = '',
    this.text = '',
    this.pattern = '',
    this.json = '',
    this.https = true,
    this.port = 443,
  });

  static const allTypes = [
    'Header',
    'Query',
    'ExactQuery',
    'ExactBody',
    'BodyContains',
    'BodyRegex',
    'JsonBodyExact',
    'JsonBody',
    'Protocol',
    'Port',
  ];

  static String labelFor(String type) => switch (type) {
        'Header' => 'Including headers',
        'Query' => 'With query parameters including',
        'ExactQuery' => 'With exact query string',
        'ExactBody' => 'With exact body',
        'BodyContains' => 'With body including',
        'BodyRegex' => 'With body matching regex',
        'JsonBodyExact' => 'With JSON body',
        'JsonBody' => 'With JSON body including',
        'Protocol' => 'With protocol (HTTP/HTTPS)',
        'Port' => 'For port number',
        _ => type,
      };

  String get label => labelFor(type);

  String summary() => switch (type) {
        'Header' => value.isEmpty ? 'Header $name' : 'Header $name ~ $value',
        'Query' => value.isEmpty ? 'Query $name' : 'Query $name=$value',
        'ExactQuery' => 'Query == ?$query',
        'ExactBody' => 'Body == "$text"',
        'BodyContains' => 'Body including "$text"',
        'BodyRegex' => 'Body /$pattern/',
        'JsonBodyExact' =>
          'JSON == ${json.replaceAll(RegExp(r'\s+'), ' ').trim()}',
        'JsonBody' =>
          'JSON including ${json.replaceAll(RegExp(r'\s+'), ' ').trim()}',
        'Protocol' => https ? 'HTTPS' : 'HTTP',
        'Port' => 'Port $port',
        _ => type,
      };

  String? problem() {
    switch (type) {
      case 'Header':
        if (name.trim().isEmpty) return 'Header name is required';
        return null;
      case 'Query':
        if (name.trim().isEmpty) return 'Query parameter name is required';
        return null;
      case 'ExactQuery':
        if (query.trim().isEmpty) return 'Query string is required';
        return null;
      case 'ExactBody':
      case 'BodyContains':
        if (text.isEmpty) return 'Body text is required';
        return null;
      case 'BodyRegex':
        if (pattern.trim().isEmpty) return 'Regex pattern is required';
        try {
          RegExp(pattern.trim());
        } catch (e) {
          return 'Invalid regex: $e';
        }
        return null;
      case 'JsonBody':
      case 'JsonBodyExact':
        if (json.trim().isEmpty) return 'JSON object is required';
        try {
          jsonDecode(json.trim());
        } catch (_) {
          return 'Invalid JSON syntax';
        }
        return null;
      case 'Port':
        if (port < 1 || port > 65535) return 'Port must be 1–65535';
        return null;
      default:
        return null;
    }
  }

  RuleCondition copy() => RuleCondition(
        type: type,
        name: name,
        value: value,
        query: query,
        text: text,
        pattern: pattern,
        json: json,
        https: https,
        port: port,
      );

  factory RuleCondition.fromJson(Map<String, dynamic> j) {
    final t = (j['type'] ?? 'Header') as String;
    return RuleCondition(
      type: t,
      name: (j['name'] ?? '') as String,
      value: (j['value'] ?? '') as String,
      query: (j['query'] ?? '') as String,
      text: (j['text'] ?? '') as String,
      pattern: (j['pattern'] ?? '') as String,
      json: (j['json'] ?? '') as String,
      https: (j['https'] ?? true) as bool,
      port: (j['port'] as num?)?.toInt() ?? 443,
    );
  }

  Map<String, dynamic> toJson() => switch (type) {
        'Header' => {'type': 'Header', 'name': name, 'value': value},
        'Query' => {'type': 'Query', 'name': name, 'value': value},
        'ExactQuery' => {'type': 'ExactQuery', 'query': query},
        'ExactBody' => {'type': 'ExactBody', 'text': text},
        'BodyContains' => {'type': 'BodyContains', 'text': text},
        'BodyRegex' => {'type': 'BodyRegex', 'pattern': pattern},
        'JsonBodyExact' => {'type': 'JsonBodyExact', 'json': json},
        'JsonBody' => {'type': 'JsonBody', 'json': json},
        'Protocol' => {'type': 'Protocol', 'https': https},
        'Port' => {'type': 'Port', 'port': port},
        _ => {'type': type},
      };
}

class RuleAction {
  /// Passthrough, Respond, RespondFile, Transform, Forward, Delay, Close, Timeout,
  /// PauseRequest, PauseResponse, PauseBoth
  String type;

  // Respond / RespondFile
  int status;
  String headers;
  String body;
  String path;

  // Transform
  String reqJsonPatch;
  int respStatus;
  String respJsonPatch;
  String reqHeaders;
  String reqFind;
  String reqReplace;
  bool reqRegex;
  String respHeaders;
  String respFind;
  String respReplace;
  bool respRegex;

  // Forward
  String target;

  // Delay
  int ms;

  RuleAction({
    this.type = 'Respond',
    this.status = 200,
    this.headers = 'Content-Type: application/json',
    this.body = '{"mocked": true}',
    this.path = '',
    this.reqJsonPatch = '',
    this.respStatus = 0,
    this.respJsonPatch = '',
    this.reqHeaders = '',
    this.reqFind = '',
    this.reqReplace = '',
    this.reqRegex = false,
    this.respHeaders = '',
    this.respFind = '',
    this.respReplace = '',
    this.respRegex = false,
    this.target = '',
    this.ms = 1000,
  });

  static const editableTypes = [
    'Respond',
    'Transform',
    'Close',
    'Timeout',
    'Delay',
    'Forward',
    'RespondFile',
    'Passthrough',
  ];

  static String labelFor(String type) => switch (type) {
        'Respond' => 'Return a fixed response',
        'RespondFile' => 'Return a response from a file',
        'Transform' => 'Transform the real request or response automatically',
        'Forward' => 'Forward the request to a different host',
        'Delay' => 'Wait before continuing',
        'Close' => 'Close the connection',
        'Timeout' => 'Time out with no response',
        'Passthrough' => 'Pass the request on to its destination',
        'PauseRequest' => 'Pause the request to manually edit it',
        'PauseResponse' => 'Pause the response to manually edit it',
        'PauseBoth' => 'Pause the request & response to manually edit them',
        _ => type,
      };

  String get label => labelFor(type);

  String get shortSummary {
    switch (type) {
      case 'Respond':
        return 'Mock $status';
      case 'RespondFile':
        return 'File $status';
      case 'Transform':
        final parts = <String>[];
        if (reqJsonPatch.trim().isNotEmpty ||
            reqHeaders.trim().isNotEmpty ||
            reqFind.isNotEmpty) {
          parts.add('Req');
        }
        if (respStatus >= 100) {
          parts.add('Status $respStatus');
        }
        if (respJsonPatch.trim().isNotEmpty ||
            respHeaders.trim().isNotEmpty ||
            respFind.isNotEmpty) {
          parts.add('Resp');
        }
        return parts.isEmpty ? 'Transform' : 'Transform (${parts.join(' · ')})';
      case 'Forward':
        return target.trim().isEmpty ? 'Forward' : 'Forward → ${target.trim()}';
      case 'Delay':
        return ms >= 1000
            ? 'Delay ${(ms / 1000).toStringAsFixed(ms % 1000 == 0 ? 0 : 1)}s'
            : 'Delay ${ms}ms';
      case 'Close':
        return 'Close connection';
      case 'Timeout':
        return 'Time out';
      case 'Passthrough':
        return 'Pass through';
      default:
        return label;
    }
  }

  List<String> problems() {
    final out = <String>[];
    if (type == 'Respond' || type == 'RespondFile') {
      if (status < 100 || status > 599) out.add('Status code must be 100–599');
    }
    if (type == 'RespondFile' && path.trim().isEmpty) {
      out.add('File path is required');
    }
    if (type == 'Forward' && target.trim().isEmpty) {
      out.add('Forward target URL is required');
    }
    if (type == 'Transform') {
      if (reqJsonPatch.trim().isNotEmpty) {
        try {
          final v = jsonDecode(reqJsonPatch.trim());
          if (v is! List) out.add('Request JSON patch must be a JSON array');
        } catch (_) {
          out.add('Invalid Request JSON patch');
        }
      }
      if (respJsonPatch.trim().isNotEmpty) {
        try {
          final v = jsonDecode(respJsonPatch.trim());
          if (v is! List) out.add('Response JSON patch must be a JSON array');
        } catch (_) {
          out.add('Invalid Response JSON patch');
        }
      }
      if (respStatus != 0 && (respStatus < 100 || respStatus > 599)) {
        out.add('Response status must be 0 (keep) or 100–599');
      }
    }
    return out;
  }

  RuleAction copy() => RuleAction(
        type: type,
        status: status,
        headers: headers,
        body: body,
        path: path,
        reqJsonPatch: reqJsonPatch,
        respStatus: respStatus,
        respJsonPatch: respJsonPatch,
        reqHeaders: reqHeaders,
        reqFind: reqFind,
        reqReplace: reqReplace,
        reqRegex: reqRegex,
        respHeaders: respHeaders,
        respFind: respFind,
        respReplace: respReplace,
        respRegex: respRegex,
        target: target,
        ms: ms,
      );

  factory RuleAction.fromJson(dynamic v) {
    if (v is String) {
      return RuleAction(type: v, headers: '', body: '');
    }
    if (v is Map) {
      final m = Map<String, dynamic>.from(v);
      if (m.containsKey('Respond')) {
        final d = Map<String, dynamic>.from(m['Respond'] as Map);
        return RuleAction(
          type: 'Respond',
          status: (d['status'] as num?)?.toInt() ?? 200,
          headers: (d['headers'] ?? '') as String,
          body: (d['body'] ?? '') as String,
        );
      }
      if (m.containsKey('RespondFile')) {
        final d = Map<String, dynamic>.from(m['RespondFile'] as Map);
        return RuleAction(
          type: 'RespondFile',
          status: (d['status'] as num?)?.toInt() ?? 200,
          headers: (d['headers'] ?? '') as String,
          path: (d['path'] ?? '') as String,
          body: '',
        );
      }
      if (m.containsKey('Transform')) {
        final d = Map<String, dynamic>.from(m['Transform'] as Map);
        return RuleAction(
          type: 'Transform',
          headers: '',
          body: '',
          reqJsonPatch: (d['req_json_patch'] ?? '') as String,
          respStatus: (d['resp_status'] as num?)?.toInt() ?? 0,
          respJsonPatch: (d['resp_json_patch'] ?? '') as String,
          reqHeaders: (d['req_headers'] ?? '') as String,
          reqFind: (d['req_find'] ?? '') as String,
          reqReplace: (d['req_replace'] ?? '') as String,
          reqRegex: (d['req_regex'] ?? false) as bool,
          respHeaders: (d['resp_headers'] ?? '') as String,
          respFind: (d['resp_find'] ?? '') as String,
          respReplace: (d['resp_replace'] ?? '') as String,
          respRegex: (d['resp_regex'] ?? false) as bool,
        );
      }
      if (m.containsKey('Forward')) {
        final d = Map<String, dynamic>.from(m['Forward'] as Map);
        return RuleAction(
          type: 'Forward',
          target: (d['target'] ?? '') as String,
          headers: '',
          body: '',
        );
      }
      if (m.containsKey('Delay')) {
        final d = Map<String, dynamic>.from(m['Delay'] as Map);
        return RuleAction(
          type: 'Delay',
          ms: (d['ms'] as num?)?.toInt() ?? 1000,
          headers: '',
          body: '',
        );
      }
    }
    return RuleAction(type: 'Passthrough', headers: '', body: '');
  }

  dynamic toJson() => switch (type) {
        'Respond' => {
            'Respond': {'status': status, 'headers': headers, 'body': body}
          },
        'RespondFile' => {
            'RespondFile': {'status': status, 'headers': headers, 'path': path}
          },
        'Transform' => {
            'Transform': {
              'req_json_patch': reqJsonPatch,
              'resp_status': respStatus,
              'resp_json_patch': respJsonPatch,
              'req_headers': reqHeaders,
              'req_find': reqFind,
              'req_replace': reqReplace,
              'req_regex': reqRegex,
              'resp_headers': respHeaders,
              'resp_find': respFind,
              'resp_replace': respReplace,
              'resp_regex': respRegex,
            }
          },
        'Forward' => {
            'Forward': {'target': target}
          },
        'Delay' => {
            'Delay': {'ms': ms}
          },
        _ => type,
      };
}

class RuleModel {
  int id;
  bool enabled;
  String title;
  String method;
  MatchKind kind;
  String pattern;
  bool websocket;
  List<RuleCondition> conditions;
  RuleAction action;

  RuleModel({
    required this.id,
    this.enabled = true,
    this.title = '',
    this.method = 'ANY',
    this.kind = MatchKind.urlContains,
    this.pattern = '',
    this.websocket = false,
    List<RuleCondition>? conditions,
    RuleAction? action,
  })  : conditions = conditions ?? [],
        action = action ?? RuleAction();

  String get displayName {
    if (title.trim().isNotEmpty) return title.trim();
    if (websocket) return 'WebSocket connections';
    final m = method == 'ANY' ? 'Any' : method;
    return kind == MatchKind.anything
        ? '$m requests'
        : '$m · ${pattern.trim().isEmpty ? kind.label : pattern.trim()}';
  }

  String get matchSummary {
    if (kind == MatchKind.anything) {
      return websocket ? 'Any WebSocket' : 'Any URL';
    }
    final p = pattern.trim();
    return p.isEmpty ? '${kind.label} (empty)' : p;
  }

  List<String> problems() {
    final out = <String>[];
    if (kind != MatchKind.anything && pattern.trim().isEmpty) {
      out.add('URL pattern is empty');
    }
    if (kind == MatchKind.urlRegex && pattern.trim().isNotEmpty) {
      try {
        RegExp(pattern.trim().replaceAll(r'\/', '/'));
      } catch (_) {
        out.add('Invalid URL regex');
      }
    }
    for (final c in conditions) {
      final err = c.problem();
      if (err != null) out.add(err);
    }
    out.addAll(action.problems());
    return out;
  }

  RuleModel copy({int? newId}) => RuleModel(
        id: newId ?? id,
        enabled: enabled,
        title: title,
        method: method,
        kind: kind,
        pattern: pattern,
        websocket: websocket,
        conditions: conditions.map((c) => c.copy()).toList(),
        action: action.copy(),
      );

  factory RuleModel.fromJson(Map<String, dynamic> j) {
    final conds = <RuleCondition>[];
    final jm = (j['json_body_match'] ?? '') as String;
    if (jm.trim().isNotEmpty) {
      conds.add(RuleCondition(type: 'JsonBody', json: jm));
    }
    if (j['conditions'] is List) {
      for (final c in j['conditions'] as List) {
        if (c is Map) {
          conds.add(RuleCondition.fromJson(Map<String, dynamic>.from(c)));
        }
      }
    }
    return RuleModel(
      id: (j['id'] as num?)?.toInt() ?? 1,
      enabled: (j['enabled'] ?? true) as bool,
      title: (j['title'] ?? '') as String,
      method: (j['method'] ?? 'ANY') as String,
      kind: MatchKind.fromWire(j['kind'] as String?),
      pattern: (j['pattern'] ?? '') as String,
      websocket: (j['websocket'] ?? false) as bool,
      conditions: conds,
      action: RuleAction.fromJson(j['action']),
    );
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'enabled': enabled,
        'title': title,
        'method': method,
        'kind': kind.wire,
        'pattern': pattern,
        'websocket': websocket,
        'conditions': conditions.map((c) => c.toJson()).toList(),
        'action': action.toJson(),
      };

  static String encodeList(List<RuleModel> rules) =>
      const JsonEncoder.withIndent('  ')
          .convert(rules.map((r) => r.toJson()).toList());

  /// Exports rules as an HTTP Toolkit-compatible `.htkrules` JSON document.
  static String encodeHtkRules(List<RuleModel> rules) {
    final items = <Map<String, dynamic>>[];
    for (var i = 0; i < rules.length; i++) {
      items.add(_ruleToHtkItem(rules[i], i + 1));
    }
    return const JsonEncoder.withIndent('  ').convert({
      'id': 'root',
      'title': 'We HTTP Rules',
      'items': items,
    });
  }

  /// Parses either a native RuleModel JSON array (from CoreBridge.getRules) or
  /// an HTTP Toolkit .htkrules tree.
  static List<RuleModel> parseJson(String raw) {
    final clean = raw.replaceFirst('\uFEFF', '').trim();
    if (clean.isEmpty) return [];
    dynamic root;
    try {
      root = jsonDecode(clean);
    } catch (_) {
      return [];
    }
    if (root is List) {
      var nextId = 1;
      return root.whereType<Map>().map((m) {
        final r = RuleModel.fromJson(Map<String, dynamic>.from(m));
        r.id = nextId++;
        return r;
      }).toList();
    }
    if (root is Map && root['items'] is List) {
      final out = <RuleModel>[];
      var nextId = 1;
      _collectHtkItems(root['items'] as List, () => nextId++, out);
      return out;
    }
    return [];
  }
}

void _collectHtkItems(List items, int Function() allocId, List<RuleModel> out) {
  for (final raw in items) {
    if (raw is! Map) continue;
    final item = Map<String, dynamic>.from(raw);
    final itemId = (item['id'] ?? '') as String;
    if (itemId == 'default-group' || itemId.startsWith('default-')) continue;
    if (item['items'] is List) {
      _collectHtkItems(item['items'] as List, allocId, out);
      continue;
    }
    final websocket = item['type'] == 'websocket';
    final enabled = (item['activated'] ?? true) as bool;
    final title = (item['title'] ?? '') as String;
    var method = 'ANY';
    var kind = MatchKind.anything;
    var pattern = '';
    final conditions = <RuleCondition>[];

    if (item['matchers'] is List) {
      for (final mRaw in item['matchers'] as List) {
        if (mRaw is! Map) continue;
        final m = Map<String, dynamic>.from(mRaw);
        switch (m['type']) {
          case 'method':
            final ui = (m['uiType'] as String?)?.toUpperCase();
            if (ui != null && kHttpMethods.contains(ui)) {
              method = ui;
            } else {
              method = switch ((m['method'] as num?)?.toInt()) {
                0 => 'GET',
                1 => 'POST',
                2 => 'PUT',
                3 => 'DELETE',
                4 => 'PATCH',
                5 => 'HEAD',
                6 => 'OPTIONS',
                _ => 'ANY',
              };
            }
            break;
          case 'regex-path':
          case 'regex-url':
            final src = ((m['regexSource'] ?? '') as String)
                .replaceAll(r'\/', '/');
            final flags = (m['regexFlags'] ?? '') as String;
            kind = MatchKind.urlRegex;
            pattern = flags.contains('i') ? '(?i)$src' : src;
            break;
          case 'simple-path':
            final p = (m['path'] ?? '') as String;
            kind = p.contains('://') ? MatchKind.urlExact : MatchKind.urlContains;
            pattern = p;
            break;
          case 'host':
            kind = MatchKind.hostIs;
            pattern = (m['host'] ?? '') as String;
            break;
          case 'hostname':
            kind = MatchKind.hostIs;
            pattern = (m['hostname'] ?? '') as String;
            break;
          case 'json-body-matching':
          case 'json-body':
            if (m['body'] != null) {
              conditions.add(RuleCondition(
                type: 'JsonBody',
                json: const JsonEncoder.withIndent('  ').convert(m['body']),
              ));
            }
            break;
          case 'header':
            if (m['headers'] is Map) {
              (m['headers'] as Map).forEach((k, v) {
                conditions.add(RuleCondition(
                  type: 'Header',
                  name: '$k',
                  value: '${v ?? ''}',
                ));
              });
            }
            break;
          case 'query':
            if (m['queryObject'] is Map) {
              (m['queryObject'] as Map).forEach((k, v) {
                conditions.add(RuleCondition(
                  type: 'Query',
                  name: '$k',
                  value: '${v ?? ''}',
                ));
              });
            }
            break;
          case 'raw-body-includes':
          case 'raw-body':
            conditions.add(RuleCondition(
              type: 'BodyContains',
              text: (m['content'] ?? '') as String,
            ));
            break;
          case 'raw-body-regexp':
            conditions.add(RuleCondition(
              type: 'BodyRegex',
              pattern: (m['regexString'] ?? m['regexSource'] ?? '') as String,
            ));
            break;
          case 'protocol':
            final proto = (m['protocol'] ?? '') as String;
            conditions.add(RuleCondition(
              type: 'Protocol',
              https: proto.startsWith('https') || proto.startsWith('wss'),
            ));
            break;
          case 'port':
            final port = (m['port'] is num)
                ? (m['port'] as num).toInt()
                : int.tryParse('${m['port'] ?? ''}') ?? 0;
            if (port > 0) {
              conditions.add(RuleCondition(type: 'Port', port: port));
            }
            break;
        }
      }
    }

    final steps = item['steps'];
    final action = (steps is List && steps.isNotEmpty && steps.first is Map)
        ? _parseHtkStep(Map<String, dynamic>.from(steps.first as Map))
        : RuleAction(type: 'Passthrough', headers: '', body: '');

    out.add(RuleModel(
      id: allocId(),
      enabled: enabled,
      title: title,
      method: method,
      kind: kind,
      pattern: pattern,
      websocket: websocket,
      conditions: conditions,
      action: action,
    ));
  }
}

String _htkHeaders(dynamic v) {
  if (v is! Map) return '';
  return v.entries
      .map((e) => e.value == null ? '-${e.key}' : '${e.key}: ${e.value}')
      .join('\n');
}

RuleAction _parseHtkStep(Map<String, dynamic> step) {
  final uiType = (step['uiType'] ?? '') as String;
  final stype = (step['type'] ?? '') as String;
  if (uiType == 'req-res-transformer' ||
      step.containsKey('transformRequest') ||
      step.containsKey('transformResponse')) {
    final treq = step['transformRequest'] is Map
        ? Map<String, dynamic>.from(step['transformRequest'] as Map)
        : const <String, dynamic>{};
    final tresp = step['transformResponse'] is Map
        ? Map<String, dynamic>.from(step['transformResponse'] as Map)
        : const <String, dynamic>{};
    return RuleAction(
      type: 'Transform',
      headers: '',
      body: '',
      reqJsonPatch: treq['patchJsonBody'] != null
          ? const JsonEncoder.withIndent('  ').convert(treq['patchJsonBody'])
          : '',
      respStatus: (tresp['replaceStatus'] as num?)?.toInt() ?? 0,
      respJsonPatch: tresp['patchJsonBody'] != null
          ? const JsonEncoder.withIndent('  ').convert(tresp['patchJsonBody'])
          : '',
      reqHeaders: _htkHeaders(treq['updateHeaders']),
      respHeaders: _htkHeaders(tresp['updateHeaders']),
    );
  }
  return switch (stype) {
    'simple' => RuleAction(
        type: 'Respond',
        status: (step['status'] as num?)?.toInt() ?? 200,
        headers: _htkHeaders(step['headers']),
        body: (step['data'] ?? '') as String,
      ),
    'file' => RuleAction(
        type: 'RespondFile',
        status: (step['status'] as num?)?.toInt() ?? 200,
        headers: _htkHeaders(step['headers']),
        path: (step['filePath'] ?? '') as String,
        body: '',
      ),
    'close-connection' => RuleAction(type: 'Close', headers: '', body: ''),
    'timeout' => RuleAction(type: 'Timeout', headers: '', body: ''),
    'delay' => RuleAction(
        type: 'Delay',
        ms: (step['delayMs'] as num?)?.toInt() ?? 1000,
        headers: '',
        body: '',
      ),
    'forward-to-location' => RuleAction(
        type: 'Forward',
        target: (step['forwardingTo'] ?? step['target'] ?? '') as String,
        headers: '',
        body: '',
      ),
    _ => RuleAction(type: 'Passthrough', headers: '', body: ''),
  };
}

Map<String, dynamic> _ruleToHtkItem(RuleModel r, int idx) {
  final matchers = <Map<String, dynamic>>[];

  if (!r.websocket && r.method.toUpperCase() != 'ANY') {
    final m = r.method.toUpperCase();
    final code = switch (m) {
      'GET' => 0,
      'POST' => 1,
      'PUT' => 2,
      'DELETE' => 3,
      'PATCH' => 4,
      'HEAD' => 5,
      'OPTIONS' => 6,
      _ => null,
    };
    matchers.add({
      'type': 'method',
      if (code != null) 'method': code,
      'uiType': m,
    });
  }

  final pat = r.pattern.trim();
  switch (r.kind) {
    case MatchKind.anything:
      break;
    case MatchKind.hostIs:
      if (pat.isNotEmpty) {
        matchers.add({'type': 'host', 'host': pat});
      }
      break;
    case MatchKind.urlExact:
      if (pat.isNotEmpty) {
        matchers.add({'type': 'simple-path', 'path': pat});
      }
      break;
    case MatchKind.urlContains:
      if (pat.isNotEmpty) {
        matchers.add({'type': 'simple-path', 'path': pat});
      }
      break;
    case MatchKind.pathStarts:
      if (pat.isNotEmpty) {
        final escaped = RegExp.escape(pat).replaceAll('/', r'\/');
        matchers.add({
          'type': 'regex-path',
          'regexSource': '^https?:\\/\\/[^\\/]+$escaped.*',
          'regexFlags': '',
        });
      }
      break;
    case MatchKind.urlRegex:
      if (pat.isNotEmpty) {
        var src = pat;
        var flags = '';
        if (src.startsWith('(?i)')) {
          src = src.substring(4);
          flags = 'i';
        }
        matchers.add({
          'type': 'regex-path',
          'regexSource': src,
          'regexFlags': flags,
        });
      }
      break;
  }

  final headerMap = <String, String>{};
  final queryMap = <String, String>{};

  for (final c in r.conditions) {
    switch (c.type) {
      case 'Header':
        if (c.name.trim().isNotEmpty) {
          headerMap[c.name.trim()] = c.value;
        }
        break;
      case 'Query':
        if (c.name.trim().isNotEmpty) {
          queryMap[c.name.trim()] = c.value;
        }
        break;
      case 'ExactQuery':
        if (c.query.trim().isNotEmpty) {
          final parsed = Uri.splitQueryString(
              c.query.trim().replaceFirst(RegExp(r'^\?'), ''));
          queryMap.addAll(parsed);
        }
        break;
      case 'ExactBody':
        matchers.add({'type': 'raw-body', 'content': c.text});
        break;
      case 'BodyContains':
        matchers.add({'type': 'raw-body-includes', 'content': c.text});
        break;
      case 'BodyRegex':
        matchers.add({'type': 'raw-body-regexp', 'regexString': c.pattern});
        break;
      case 'JsonBodyExact':
      case 'JsonBody':
        try {
          matchers.add({
            'type': c.type == 'JsonBodyExact'
                ? 'json-body'
                : 'json-body-matching',
            'body': jsonDecode(c.json.trim()),
          });
        } catch (_) {}
        break;
      case 'Protocol':
        matchers.add({
          'type': 'protocol',
          'protocol': c.https ? 'https' : 'http',
        });
        break;
      case 'Port':
        matchers.add({'type': 'port', 'port': c.port});
        break;
    }
  }

  if (headerMap.isNotEmpty) {
    matchers.add({'type': 'header', 'headers': headerMap});
  }
  if (queryMap.isNotEmpty) {
    matchers.add({'type': 'query', 'queryObject': queryMap});
  }

  return {
    'id': 'wehttp-rule-$idx',
    'type': r.websocket ? 'websocket' : 'http',
    'title': r.title.trim().isNotEmpty ? r.title.trim() : r.displayName,
    'activated': r.enabled,
    'matchers': matchers,
    'steps': [_actionToHtkStep(r.action)],
  };
}

Map<String, dynamic> _parseHeaderLinesToHtk(String raw) {
  final out = <String, dynamic>{};
  for (final line in raw.split('\n')) {
    final s = line.trim();
    if (s.isEmpty) continue;
    if (s.startsWith('-')) {
      final k = s.substring(1).trim();
      if (k.isNotEmpty) out[k] = null;
      continue;
    }
    final colon = s.indexOf(':');
    if (colon > 0) {
      final k = s.substring(0, colon).trim();
      final v = s.substring(colon + 1).trim();
      if (k.isNotEmpty) out[k] = v;
    }
  }
  return out;
}

Map<String, dynamic> _actionToHtkStep(RuleAction a) {
  switch (a.type) {
    case 'Respond':
      final hdrs = _parseHeaderLinesToHtk(a.headers);
      return {
        'type': 'simple',
        'status': a.status,
        if (hdrs.isNotEmpty) 'headers': hdrs,
        'data': a.body,
      };
    case 'RespondFile':
      final hdrs = _parseHeaderLinesToHtk(a.headers);
      return {
        'type': 'file',
        'status': a.status,
        if (hdrs.isNotEmpty) 'headers': hdrs,
        'filePath': a.path,
      };
    case 'Transform':
      final treq = <String, dynamic>{};
      final tresp = <String, dynamic>{};
      final reqHdrs = _parseHeaderLinesToHtk(a.reqHeaders);
      if (reqHdrs.isNotEmpty) treq['updateHeaders'] = reqHdrs;
      if (a.reqJsonPatch.trim().isNotEmpty) {
        try {
          treq['patchJsonBody'] = jsonDecode(a.reqJsonPatch.trim());
        } catch (_) {}
      }
      if (a.respStatus >= 100 && a.respStatus <= 599) {
        tresp['replaceStatus'] = a.respStatus;
      }
      final respHdrs = _parseHeaderLinesToHtk(a.respHeaders);
      if (respHdrs.isNotEmpty) tresp['updateHeaders'] = respHdrs;
      if (a.respJsonPatch.trim().isNotEmpty) {
        try {
          tresp['patchJsonBody'] = jsonDecode(a.respJsonPatch.trim());
        } catch (_) {}
      }
      return {
        'type': 'passthrough',
        'uiType': 'req-res-transformer',
        if (treq.isNotEmpty) 'transformRequest': treq,
        if (tresp.isNotEmpty) 'transformResponse': tresp,
      };
    case 'Forward':
      return {
        'type': 'forward-to-location',
        'forwardingTo': a.target.trim(),
      };
    case 'Delay':
      return {
        'type': 'delay',
        'delayMs': a.ms,
      };
    case 'Close':
      return {'type': 'close-connection'};
    case 'Timeout':
      return {'type': 'timeout'};
    default:
      return {'type': 'passthrough'};
  }
}
