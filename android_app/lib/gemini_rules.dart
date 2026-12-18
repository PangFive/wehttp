import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'core.dart';
import 'rules.dart';
import 'theme.dart';

const kGeminiModels = [
  'gemini-3.5-flash-lite',
  'gemini-3.1-flash-lite',
  'gemini-3.5-flash',
];

const kGeminiFallbackOrder = [
  'gemini-3.5-flash-lite',
  'gemini-3.1-flash-lite',
  'gemini-3.5-flash',
  'gemini-3.8-flash',
];

class GeminiChatResult {
  final String text;
  final String usedModel;
  final bool fellBack;
  const GeminiChatResult({
    required this.text,
    required this.usedModel,
    this.fellBack = false,
  });
}

class GeminiChatMessage {
  final String role; // 'user' | 'model'
  final String text;
  final String displayText;
  final List<RuleModel> suggestedRules;
  final String? usedModel;
  final bool isError;

  const GeminiChatMessage({
    required this.role,
    required this.text,
    required this.displayText,
    this.suggestedRules = const [],
    this.usedModel,
    this.isError = false,
  });
}

class GeminiRuleClient {
  static String buildSystemPrompt({
    RuleModel? currentRule,
    List<RuleModel> existingRules = const [],
    bool singleRuleMode = true,
  }) {
    final modeNote = singleRuleMode
        ? 'User sedang membuat/mengedit SATU rule. Kembalikan 1 objek rule di dalam blok ```json ... ```.'
        : 'User sedang mengelola daftar rules. Kamu boleh mengembalikan 1 objek rule atau array beberapa rule di dalam blok ```json ... ```.';

    String existingCtx = '';
    if (currentRule != null) {
      existingCtx =
          '\n\nRule yang sedang dibuka user saat ini:\n```json\n${const JsonEncoder.withIndent('  ').convert(currentRule.toJson())}\n```';
    } else if (existingRules.isNotEmpty) {
      final listJson = const JsonEncoder.withIndent('  ')
          .convert([for (final r in existingRules) r.toJson()]);
      existingCtx =
          '\n\nDaftar rules yang saat ini ada di We HTTP user (${existingRules.length} rule, berurutan dari atas ke bawah — rule aktif pertama yang cocok akan menang):\n```json\n$listJson\n```';
    } else {
      existingCtx = '\n\nSaat ini user belum memiliki rule tersimpan (daftar rules kosong).';
    }

    return '''
Kamu adalah asisten AI ahli HTTP proxy & traffic rewriting untuk aplikasi Android **We HTTP**.
Jawab selalu dengan Bahasa Indonesia yang ringkas, jelas, dan membantu.
$modeNote

Ketika kamu mengusulkan rule baru atau hasil edit rule, WAJIB sertakan tepat satu blok kode ```json ... ``` berisi JSON valid yang mengikuti schema RuleModel di bawah ini (selain penjelasan singkat di luar blok JSON).

Schema RuleModel:
{
  "enabled": true,
  "title": "Nama rule yang jelas",
  "method": "ANY" | "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS",
  "kind": "Anything" | "HostIs" | "UrlExact" | "UrlRegex" | "UrlContains" | "PathStarts",
  "pattern": "string pola URL/host/path (kosong jika kind=Anything)",
  "websocket": false,
  "conditions": [
    // Opsional, pilih dari tipe berikut:
    // {"type": "Header", "name": "Authorization", "value": "Bearer"},
    // {"type": "Query", "name": "key", "value": "val"},
    // {"type": "ExactQuery", "query": "a=1&b=2"},
    // {"type": "BodyContains", "text": "kata"},
    // {"type": "ExactBody", "text": "exact"},
    // {"type": "BodyRegex", "pattern": "regex"},
    // {"type": "JsonBody", "json": "{\\"key\\": \\"val\\"}"},
    // {"type": "JsonBodyExact", "json": "{\\"key\\": \\"val\\"}"},
    // {"type": "Protocol", "https": true},
    // {"type": "Port", "port": 443}
  ],
  "action":
    // Pilih SALAH SATU bentuk action berikut:
    // 1) Mock response statis:
    // {"Respond": {"status": 200, "headers": "Content-Type: application/json", "body": "{\\"ok\\":true}"}}
    // 2) Ubah request/response nyata (RFC 6902 JSON Patch untuk req_json_patch / resp_json_patch):
    // {"Transform": {
    //   "req_json_patch": "[{\\"op\\":\\"replace\\",\\"path\\":\\"/field\\",\\"value\\":true}]",
    //   "resp_status": 0,
    //   "resp_json_patch": "",
    //   "req_headers": "X-Custom: 1\\n-X-Remove",
    //   "req_find": "", "req_replace": "", "req_regex": false,
    //   "resp_headers": "",
    //   "resp_find": "", "resp_replace": "", "resp_regex": false
    // }}
    // 3) Forward ke host lain:
    // {"Forward": {"target": "https://staging.example.com"}}
    // 4) Tunda request (ms):
    // {"Delay": {"ms": 1500}}
    // 5) Tutup koneksi / Timeout / Passthrough (string langsung):
    // "Close" | "Timeout" | "Passthrough"
}

Aturan penting:
- Field `json`, `req_json_patch`, dan `resp_json_patch` bertipe STRING yang berisi JSON valid.
- Untuk `resp_status` di Transform, gunakan `0` jika tidak ingin mengubah status code.
- Jangan mengarang field di luar schema di atas.
- Jika user hanya bertanya konsep tanpa minta buat/ubah rule, jawab singkat tanpa blok JSON.$existingCtx
''';
  }

  static Future<List<String>> fetchModels(String apiKey) async {
    final key = apiKey.trim();
    if (key.isEmpty) throw Exception('API Key belum diisi');
    final uri = Uri.https(
      'generativelanguage.googleapis.com',
      '/v1beta/models',
      {'pageSize': '100'},
    );
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 15);
    try {
      final req = await client.getUrl(uri);
      req.headers.set('x-goog-api-key', key);
      final resp = await req.close().timeout(const Duration(seconds: 25));
      final body = await resp.transform(utf8.decoder).join();
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        String msg = 'HTTP ${resp.statusCode}';
        try {
          final errJson = jsonDecode(body);
          if (errJson is Map && errJson['error'] is Map) {
            msg = (errJson['error']['message'] ?? msg).toString();
          }
        } catch (_) {}
        throw Exception(msg);
      }
      final parsed = jsonDecode(body);
      final rawModels =
          (parsed is Map && parsed['models'] is List) ? parsed['models'] as List : const [];
      final out = <String>[];
      for (final item in rawModels) {
        if (item is! Map) continue;
        final methods = item['supportedGenerationMethods'];
        if (methods is! List || !methods.contains('generateContent')) continue;
        final fullName = (item['name'] ?? '').toString();
        final id = fullName.startsWith('models/') ? fullName.substring(7) : fullName;
        if (!id.startsWith('gemini-')) continue;
        if (id.contains('embedding') ||
            id.contains('tts') ||
            id.contains('image') ||
            id.contains('audio') ||
            id.contains('robotics') ||
            id.contains('computer-use')) {
          continue;
        }
        out.add(id);
      }
      out.sort((a, b) => b.compareTo(a));
      return out;
    } finally {
      client.close(force: true);
    }
  }

  static Future<GeminiChatResult> sendChat({
    required String apiKey,
    required String model,
    required String systemPrompt,
    required List<GeminiChatMessage> history,
    required String userText,
  }) async {
    final contents = <Map<String, dynamic>>[
      for (final m in history.where((e) => !e.isError))
        {
          'role': m.role == 'user' ? 'user' : 'model',
          'parts': [
            {'text': m.text},
          ],
        },
      {
        'role': 'user',
        'parts': [
          {'text': userText},
        ],
      },
    ];

    final payload = jsonEncode({
      'systemInstruction': {
        'parts': [
          {'text': systemPrompt},
        ],
      },
      'contents': contents,
      'generationConfig': {
        'temperature': 0.25,
      },
    });

    Future<String> callModel(String targetModel, Duration timeout) async {
      final uri = Uri.https(
        'generativelanguage.googleapis.com',
        '/v1beta/models/$targetModel:generateContent',
      );
      final client = HttpClient()
        ..connectionTimeout = const Duration(seconds: 15)
        ..idleTimeout = const Duration(seconds: 30);
      try {
        final req = await client.postUrl(uri);
        req.headers.contentType = ContentType.json;
        req.headers.set('x-goog-api-key', apiKey.trim());
        req.headers.set(HttpHeaders.connectionHeader, 'close');
        req.add(utf8.encode(payload));
        final resp = await req.close().timeout(timeout);
        final body = await resp.transform(utf8.decoder).join().timeout(timeout);

        if (resp.statusCode < 200 || resp.statusCode >= 300) {
          String msg = 'HTTP ${resp.statusCode}';
          try {
            final errJson = jsonDecode(body);
            if (errJson is Map && errJson['error'] is Map) {
              msg = (errJson['error']['message'] ?? msg).toString();
            }
          } catch (_) {}
          throw _GeminiHttpError(resp.statusCode, msg);
        }

        final parsed = jsonDecode(body);
        if (parsed is Map && parsed['candidates'] is List) {
          final candidates = parsed['candidates'] as List;
          if (candidates.isNotEmpty && candidates.first is Map) {
            final content = candidates.first['content'];
            if (content is Map && content['parts'] is List) {
              final parts = (content['parts'] as List)
                  .whereType<Map>()
                  .where((p) => p['thought'] != true)
                  .map((p) => (p['text'] ?? '').toString())
                  .where((s) => s.isNotEmpty)
                  .join('');
              if (parts.isNotEmpty) return parts;
            }
          }
        }
        throw Exception('Respons Gemini kosong');
      } finally {
        client.close(force: true);
      }
    }

    final candidates = <String>[
      model,
      for (final fb in kGeminiFallbackOrder)
        if (fb != model) fb,
    ];

    Object? lastErr;
    for (var i = 0; i < candidates.length; i++) {
      final target = candidates[i];
      final timeout = i == 0
          ? const Duration(seconds: 18)
          : const Duration(seconds: 30);
      try {
        final reply = await callModel(target, timeout);
        return GeminiChatResult(
          text: reply,
          usedModel: target,
          fellBack: i > 0,
        );
      } on _GeminiHttpError catch (e) {
        lastErr = e;
        // Do not fallback on auth/bad-request errors (400/401/403)
        if (e.statusCode == 400 || e.statusCode == 401 || e.statusCode == 403) {
          rethrow;
        }
        // Fallback on 404 / 429 / 500 / 503
      } catch (e) {
        lastErr = e;
      }
    }
    throw Exception(lastErr?.toString() ?? 'Semua model Gemini sedang sibuk');
  }

  /// Extracts RuleModel list from markdown ```json ... ``` blocks or raw JSON in Gemini's reply.
  static (String displayText, List<RuleModel> rules) parseReply(String raw) {
    final rules = <RuleModel>[];
    final fenceRe = RegExp(r'```(?:json)?\s*([\s\S]*?)```', caseSensitive: false);
    var cleaned = raw;

    for (final m in fenceRe.allMatches(raw)) {
      final block = (m.group(1) ?? '').trim();
      final extracted = _tryParseRulesJson(block);
      if (extracted.isNotEmpty) {
        rules.addAll(extracted);
        cleaned = cleaned.replaceFirst(m.group(0)!, '').trim();
      }
    }

    if (rules.isEmpty) {
      final trimmed = raw.trim();
      if (trimmed.startsWith('{') || trimmed.startsWith('[')) {
        final extracted = _tryParseRulesJson(trimmed);
        if (extracted.isNotEmpty) {
          rules.addAll(extracted);
          cleaned = 'Rule siap diterapkan:';
        }
      }
    }

    return (cleaned.isEmpty ? 'Rule siap diterapkan:' : cleaned, rules);
  }

  static List<RuleModel> _tryParseRulesJson(String block) {
    if (block.isEmpty) return [];
    try {
      final decoded = jsonDecode(block);
      if (decoded is List) {
        final out = <RuleModel>[];
        var id = 1;
        for (final item in decoded) {
          if (item is Map) {
            final r = _normalizeRule(Map<String, dynamic>.from(item), id++);
            if (r != null) out.add(r);
          }
        }
        return out;
      }
      if (decoded is Map) {
        final map = Map<String, dynamic>.from(decoded);
        if (map['items'] is List) {
          return RuleModel.parseJson(block);
        }
        if (map['rules'] is List) {
          return _tryParseRulesJson(jsonEncode(map['rules']));
        }
        final r = _normalizeRule(map, 1);
        return r != null ? [r] : [];
      }
    } catch (_) {}
    return [];
  }

  static RuleModel? _normalizeRule(Map<String, dynamic> m, int id) {
    if (!m.containsKey('action') &&
        !m.containsKey('kind') &&
        !m.containsKey('pattern')) {
      return null;
    }
    // Normalize any nested JSON objects inside Transform patches or JsonBody conditions
    if (m['action'] is Map) {
      final act = Map<String, dynamic>.from(m['action'] as Map);
      if (act['Transform'] is Map) {
        final tr = Map<String, dynamic>.from(act['Transform'] as Map);
        for (final key in ['req_json_patch', 'resp_json_patch']) {
          if (tr[key] is List || tr[key] is Map) {
            tr[key] = const JsonEncoder.withIndent('  ').convert(tr[key]);
          }
        }
        act['Transform'] = tr;
      }
      m['action'] = act;
    }
    if (m['conditions'] is List) {
      final conds = <Map<String, dynamic>>[];
      for (final c in m['conditions'] as List) {
        if (c is Map) {
          final cm = Map<String, dynamic>.from(c);
          if (cm['json'] is Map || cm['json'] is List) {
            cm['json'] = const JsonEncoder.withIndent('  ').convert(cm['json']);
          }
          conds.add(cm);
        }
      }
      m['conditions'] = conds;
    }
    final r = RuleModel.fromJson(m);
    r.id = id;
    return r;
  }
}

class _GeminiHttpError implements Exception {
  final int statusCode;
  final String message;
  _GeminiHttpError(this.statusCode, this.message);

  @override
  String toString() => message;
}

/// Shows the Gemini AI assistant chat bottom sheet.
/// Returns the selected/generated list of [RuleModel] when the user taps Apply,
/// or null if dismissed.
Future<List<RuleModel>?> showGeminiRuleAssistant(
  BuildContext context, {
  required Core core,
  RuleModel? currentRule,
  bool singleRuleMode = true,
}) {
  return showModalBottomSheet<List<RuleModel>>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    backgroundColor: Colors.transparent,
    builder: (ctx) => _GeminiRuleChatSheet(
      core: core,
      currentRule: currentRule,
      singleRuleMode: singleRuleMode,
    ),
  );
}

class _GeminiRuleChatSheet extends StatefulWidget {
  final Core core;
  final RuleModel? currentRule;
  final bool singleRuleMode;

  const _GeminiRuleChatSheet({
    required this.core,
    this.currentRule,
    required this.singleRuleMode,
  });

  @override
  State<_GeminiRuleChatSheet> createState() => _GeminiRuleChatSheetState();
}

class _GeminiRuleChatSheetState extends State<_GeminiRuleChatSheet> {
  final _inputCtl = TextEditingController();
  final _keyCtl = TextEditingController();
  final _scrollCtl = ScrollController();
  final List<GeminiChatMessage> _messages = [];
  bool _sending = false;
  bool _showKeySetup = false;

  @override
  void initState() {
    super.initState();
    _keyCtl.text = widget.core.geminiApiKey;
    _showKeySetup = widget.core.geminiApiKey.trim().isEmpty;
  }

  @override
  void dispose() {
    _inputCtl.dispose();
    _keyCtl.dispose();
    _scrollCtl.dispose();
    super.dispose();
  }

  void _scrollToBottom() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_scrollCtl.hasClients) {
        _scrollCtl.animateTo(
          _scrollCtl.position.maxScrollExtent,
          duration: const Duration(milliseconds: 220),
          curve: Curves.easeOut,
        );
      }
    });
  }

  Future<void> _saveApiKey() async {
    final key = _keyCtl.text.trim();
    if (key.isEmpty) return;
    await widget.core.setGeminiConfig(apiKey: key);
    if (!mounted) return;
    setState(() => _showKeySetup = false);
  }

  Future<void> _send([String? preset]) async {
    final text = (preset ?? _inputCtl.text).trim();
    if (text.isEmpty || _sending) return;
    final apiKey = widget.core.geminiApiKey.trim();
    if (apiKey.isEmpty) {
      setState(() => _showKeySetup = true);
      return;
    }

    _inputCtl.clear();
    final historySnapshot = List<GeminiChatMessage>.from(_messages);
    setState(() {
      _messages.add(GeminiChatMessage(
        role: 'user',
        text: text,
        displayText: text,
      ));
      _sending = true;
    });
    _scrollToBottom();

    try {
      final res = await GeminiRuleClient.sendChat(
        apiKey: apiKey,
        model: widget.core.geminiModel,
        systemPrompt: GeminiRuleClient.buildSystemPrompt(
          currentRule: widget.currentRule,
          existingRules: widget.core.rules,
          singleRuleMode: widget.singleRuleMode,
        ),
        history: historySnapshot,
        userText: text,
      );
      final (displayText, suggested) = GeminiRuleClient.parseReply(res.text);
      if (!mounted) return;
      setState(() {
        _messages.add(GeminiChatMessage(
          role: 'model',
          text: res.text,
          displayText: displayText,
          suggestedRules: suggested,
          usedModel: res.fellBack ? res.usedModel : null,
        ));
      });
    } catch (e) {
      if (!mounted) return;
      final cleanErr = '$e'.replaceFirst('Exception: ', '');
      setState(() {
        _messages.add(GeminiChatMessage(
          role: 'model',
          text: cleanErr,
          displayText: 'Gagal menghubungi Gemini: $cleanErr',
          isError: true,
        ));
      });
    } finally {
      if (mounted) {
        setState(() => _sending = false);
        _scrollToBottom();
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final bottomInset = MediaQuery.of(context).viewInsets.bottom;
    final isEdit = widget.currentRule != null;

    final quickPrompts = isEdit
        ? const [
            'Tambahkan delay 1500ms',
            'Ubah jadi mock response JSON 200',
            'Tambahkan filter header Authorization',
            'Ubah status response jadi 201',
          ]
        : [
            if (widget.core.rules.isNotEmpty) 'Analisis rules yang ada saat ini',
            'Mock GET /api/user jadi JSON 200',
            'Tutup koneksi ke host analytics.example.com',
            'Ubah field "premium" jadi true di response JSON',
            'Delay semua request ke /api/slow selama 2 detik',
          ];

    return Container(
      height: MediaQuery.of(context).size.height * 0.86,
      margin: EdgeInsets.only(bottom: bottomInset),
      decoration: BoxDecoration(
        color: p.bg,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(20)),
        border: Border(top: BorderSide(color: p.border, width: 1)),
      ),
      child: Column(
        children: [
          // Drag handle
          Container(
            margin: const EdgeInsets.only(top: 10, bottom: 6),
            width: 38,
            height: 4,
            decoration: BoxDecoration(
              color: p.border,
              borderRadius: BorderRadius.circular(2),
            ),
          ),

          // Header
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 8, 10),
            child: Row(
              children: [
                Container(
                  width: 34,
                  height: 34,
                  decoration: BoxDecoration(
                    gradient: const LinearGradient(
                      colors: [Pal.blue, Pal.pop],
                      begin: Alignment.topLeft,
                      end: Alignment.bottomRight,
                    ),
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: const Icon(Icons.auto_awesome,
                      color: Colors.white, size: 19),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        'Asisten AI Gemini',
                        style: TextStyle(
                          color: p.text,
                          fontSize: 16,
                          fontWeight: FontWeight.w800,
                        ),
                      ),
                      Text(
                        isEdit
                            ? 'Edit rule dengan chat · ${widget.core.geminiModel}'
                            : 'Buat rule otomatis · ${widget.core.geminiModel}',
                        style: TextStyle(color: p.muted, fontSize: 11.5),
                      ),
                    ],
                  ),
                ),
                IconButton(
                  tooltip: 'Atur API Key & Model',
                  onPressed: () =>
                      setState(() => _showKeySetup = !_showKeySetup),
                  icon: Icon(
                    Icons.vpn_key_outlined,
                    size: 20,
                    color: _showKeySetup ? Pal.pop : p.muted,
                  ),
                ),
                IconButton(
                  tooltip: 'Tutup',
                  onPressed: () => Navigator.of(context).pop(),
                  icon: Icon(Icons.close, color: p.muted),
                ),
              ],
            ),
          ),
          Divider(height: 1, color: p.border),

          // Optional API key & model setup bar
          if (_showKeySetup)
            Container(
              color: p.surface,
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'Gemini API Key',
                    style: TextStyle(
                      color: p.text,
                      fontWeight: FontWeight.w700,
                      fontSize: 13,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    'Dapatkan API Key gratis di aistudio.google.com/apikey. Disimpan lokal di perangkat.',
                    style: TextStyle(color: p.muted, fontSize: 12),
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: _keyCtl,
                          obscureText: true,
                          style: mono.copyWith(color: p.text, fontSize: 13),
                          decoration: const InputDecoration(
                            hintText: 'AIza...',
                            isDense: true,
                          ),
                          onSubmitted: (_) => _saveApiKey(),
                        ),
                      ),
                      const SizedBox(width: 8),
                      FilledButton(
                        onPressed: _saveApiKey,
                        child: const Text('Simpan'),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      Text(
                        'Model tersedia (${widget.core.geminiModels.length})',
                        style: TextStyle(
                          color: p.muted,
                          fontSize: 11.5,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const Spacer(),
                      TextButton.icon(
                        onPressed: widget.core.syncingGeminiModels
                            ? null
                            : () async {
                                await widget.core.syncGeminiModels();
                                if (mounted) setState(() {});
                              },
                        icon: widget.core.syncingGeminiModels
                            ? const SizedBox(
                                width: 12,
                                height: 12,
                                child:
                                    CircularProgressIndicator(strokeWidth: 2),
                              )
                            : const Icon(Icons.sync, size: 15),
                        label: const Text('Sinkron',
                            style: TextStyle(fontSize: 11.5)),
                        style: TextButton.styleFrom(
                          padding: const EdgeInsets.symmetric(horizontal: 8),
                          minimumSize: const Size(0, 28),
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        ),
                      ),
                    ],
                  ),
                  if (widget.core.geminiModelsError != null) ...[
                    const SizedBox(height: 4),
                    Text(
                      widget.core.geminiModelsError!,
                      style: const TextStyle(color: Pal.red, fontSize: 11.5),
                    ),
                  ],
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      for (final m in widget.core.geminiModels)
                        ChoiceChip(
                          label: Text(m, style: const TextStyle(fontSize: 11.5)),
                          selected: widget.core.geminiModel == m,
                          onSelected: (_) async {
                            await widget.core.setGeminiConfig(model: m);
                            if (mounted) setState(() {});
                          },
                        ),
                    ],
                  ),
                ],
              ),
            ),

          // Messages area
          Expanded(
            child: _messages.isEmpty
                ? ListView(
                    padding: const EdgeInsets.all(16),
                    children: [
                      Container(
                        padding: const EdgeInsets.all(14),
                        decoration: BoxDecoration(
                          color: p.surface,
                          borderRadius: BorderRadius.circular(14),
                          border: Border.all(color: p.border),
                        ),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              isEdit
                                  ? 'Jelaskan perubahan yang kamu inginkan pada rule ini:'
                                  : 'Jelaskan rule HTTP(S) yang ingin kamu buat:',
                              style: TextStyle(
                                color: p.text,
                                fontWeight: FontWeight.w700,
                                fontSize: 14,
                              ),
                            ),
                            const SizedBox(height: 6),
                            Text(
                              'Gemini akan menyusun matcher, kondisi, hingga JSON patch/mock response secara otomatis. Kamu bisa cek hasilnya lalu klik Terapkan.',
                              style: TextStyle(
                                color: p.muted,
                                fontSize: 12.5,
                                height: 1.4,
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 14),
                      Text(
                        'CONTOH PERINTAH',
                        style: TextStyle(
                          color: p.muted,
                          fontSize: 11,
                          fontWeight: FontWeight.w700,
                          letterSpacing: 0.7,
                        ),
                      ),
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        children: [
                          for (final q in quickPrompts)
                            ActionChip(
                              backgroundColor: p.surface,
                              side: BorderSide(color: p.border),
                              label: Text(
                                q,
                                style: TextStyle(color: p.text, fontSize: 12.5),
                              ),
                              onPressed: () => _send(q),
                            ),
                        ],
                      ),
                    ],
                  )
                : ListView.builder(
                    controller: _scrollCtl,
                    padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
                    itemCount: _messages.length + (_sending ? 1 : 0),
                    itemBuilder: (context, idx) {
                      if (idx == _messages.length) {
                        return Align(
                          alignment: Alignment.centerLeft,
                          child: Container(
                            margin: const EdgeInsets.only(bottom: 10),
                            padding: const EdgeInsets.symmetric(
                                horizontal: 14, vertical: 10),
                            decoration: BoxDecoration(
                              color: p.surface,
                              borderRadius: BorderRadius.circular(14),
                              border: Border.all(color: p.border),
                            ),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                const SizedBox(
                                  width: 14,
                                  height: 14,
                                  child: CircularProgressIndicator(
                                      strokeWidth: 2),
                                ),
                                const SizedBox(width: 10),
                                Text(
                                  'Gemini sedang menyusun rule…',
                                  style:
                                      TextStyle(color: p.muted, fontSize: 13),
                                ),
                              ],
                            ),
                          ),
                        );
                      }
                      final m = _messages[idx];
                      final isUser = m.role == 'user';
                      return Align(
                        alignment: isUser
                            ? Alignment.centerRight
                            : Alignment.centerLeft,
                        child: Container(
                          constraints: BoxConstraints(
                            maxWidth: MediaQuery.of(context).size.width *
                                (isUser ? 0.80 : 0.92),
                          ),
                          margin: const EdgeInsets.only(bottom: 12),
                          padding: EdgeInsets.fromLTRB(
                              14, isUser ? 10 : 12, 14, isUser ? 10 : 12),
                          decoration: BoxDecoration(
                            color: isUser
                                ? Pal.pop.withValues(alpha: 0.18)
                                : m.isError
                                    ? Pal.red.withValues(alpha: 0.12)
                                    : p.surface,
                            borderRadius: BorderRadius.only(
                              topLeft: Radius.circular(isUser ? 16 : 5),
                              topRight: Radius.circular(isUser ? 5 : 16),
                              bottomLeft: const Radius.circular(16),
                              bottomRight: const Radius.circular(16),
                            ),
                            border: Border.all(
                              color: isUser
                                  ? Pal.pop.withValues(alpha: 0.45)
                                  : m.isError
                                      ? Pal.red.withValues(alpha: 0.5)
                                      : p.border,
                            ),
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              if (!isUser && !m.isError)
                                Padding(
                                  padding: const EdgeInsets.only(bottom: 6),
                                  child: Row(
                                    children: [
                                      const Icon(Icons.auto_awesome,
                                          size: 13, color: Pal.lightBlue),
                                      const SizedBox(width: 5),
                                      Text(
                                        m.usedModel ?? widget.core.geminiModel,
                                        style: TextStyle(
                                          color: p.muted,
                                          fontSize: 11,
                                          fontWeight: FontWeight.w600,
                                        ),
                                      ),
                                      const Spacer(),
                                      InkWell(
                                        borderRadius: BorderRadius.circular(6),
                                        onTap: () {
                                          Clipboard.setData(ClipboardData(
                                              text: m.displayText));
                                          ScaffoldMessenger.of(context)
                                              .showSnackBar(
                                            const SnackBar(
                                              content: Text('Teks disalin'),
                                              duration: Duration(seconds: 1),
                                            ),
                                          );
                                        },
                                        child: Padding(
                                          padding: const EdgeInsets.all(2),
                                          child: Icon(Icons.copy_rounded,
                                              size: 14, color: p.muted),
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              if (isUser || m.isError)
                                SelectableText(
                                  m.displayText,
                                  style: TextStyle(
                                    color: m.isError ? Pal.red : p.text,
                                    fontSize: 13.5,
                                    height: 1.45,
                                  ),
                                )
                              else
                                _ChatMarkdownView(text: m.displayText),
                              if (m.usedModel != null) ...[
                                const SizedBox(height: 8),
                                Container(
                                  padding: const EdgeInsets.symmetric(
                                      horizontal: 8, vertical: 4),
                                  decoration: BoxDecoration(
                                    color: p.lowlight,
                                    borderRadius: BorderRadius.circular(6),
                                  ),
                                  child: Text(
                                    'Model utama sedang sibuk · dijawab oleh ${m.usedModel}',
                                    style: TextStyle(
                                      color: p.muted,
                                      fontSize: 11,
                                      fontStyle: FontStyle.italic,
                                    ),
                                  ),
                                ),
                              ],
                              if (m.suggestedRules.isNotEmpty) ...[
                                const SizedBox(height: 10),
                                for (final r in m.suggestedRules)
                                  _SuggestedRulePreview(rule: r),
                                const SizedBox(height: 8),
                                SizedBox(
                                  width: double.infinity,
                                  child: FilledButton.icon(
                                    onPressed: () => Navigator.of(context)
                                        .pop(m.suggestedRules),
                                    icon: const Icon(Icons.check_rounded,
                                        size: 18),
                                    label: Text(
                                      widget.singleRuleMode
                                          ? 'Terapkan ke Editor'
                                          : 'Tambahkan ${m.suggestedRules.length} Rule',
                                    ),
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                      );
                    },
                  ),
          ),

          // Input bar
          Container(
            padding: const EdgeInsets.fromLTRB(12, 8, 12, 12),
            decoration: BoxDecoration(
              color: p.surface,
              border: Border(top: BorderSide(color: p.border)),
            ),
            child: Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _inputCtl,
                    minLines: 1,
                    maxLines: 3,
                    textInputAction: TextInputAction.send,
                    style: TextStyle(color: p.text, fontSize: 14),
                    decoration: const InputDecoration(
                      hintText: 'Tulis instruksi untuk Gemini…',
                      isDense: true,
                    ),
                    onSubmitted: (_) => _send(),
                  ),
                ),
                const SizedBox(width: 8),
                IconButton.filled(
                  style: IconButton.styleFrom(
                    backgroundColor: Pal.pop,
                    foregroundColor: Colors.white,
                  ),
                  onPressed: _sending ? null : () => _send(),
                  icon: const Icon(Icons.send_rounded, size: 19),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _SuggestedRulePreview extends StatelessWidget {
  final RuleModel rule;
  const _SuggestedRulePreview({required this.rule});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final problems = rule.problems();
    return Container(
      width: double.infinity,
      margin: const EdgeInsets.only(bottom: 6),
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: p.lowlight,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(
          color: problems.isEmpty ? Pal.green.withValues(alpha: 0.45) : Pal.warn,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                padding:
                    const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                decoration: BoxDecoration(
                  color: Pal.lightBlue.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(4),
                ),
                child: Text(
                  rule.websocket ? 'WS' : rule.method,
                  style: const TextStyle(
                    color: Pal.lightBlue,
                    fontSize: 11,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  rule.displayName,
                  style: TextStyle(
                    color: p.text,
                    fontWeight: FontWeight.w700,
                    fontSize: 13,
                  ),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Text(
            '${rule.kind.label}: ${rule.matchSummary}',
            style: mono.copyWith(color: p.muted, fontSize: 11.5),
          ),
          const SizedBox(height: 2),
          Text(
            'Action: ${rule.action.shortSummary}',
            style: const TextStyle(
              color: Pal.green,
              fontSize: 12,
              fontWeight: FontWeight.w600,
            ),
          ),
          if (rule.conditions.isNotEmpty) ...[
            const SizedBox(height: 2),
            Text(
              'Conditions: ${rule.conditions.map((c) => c.summary()).join(' · ')}',
              style: TextStyle(color: p.muted, fontSize: 11.5),
            ),
          ],
          if (problems.isNotEmpty) ...[
            const SizedBox(height: 4),
            Text(
              'Catatan: ${problems.join(', ')}',
              style: const TextStyle(color: Pal.warn, fontSize: 11.5),
            ),
          ],
        ],
      ),
    );
  }
}

/// Lightweight Markdown renderer tailored for Gemini chat bubbles.
/// Renders headings, bullet/numbered lists, bold, italic, inline code,
/// horizontal rules, and fenced code blocks cleanly.
class _ChatMarkdownView extends StatelessWidget {
  final String text;
  const _ChatMarkdownView({required this.text});

  static final _headingRe = RegExp(r'^(#{1,3})\s+(.*)$');
  static final _bulletRe = RegExp(r'^(\s*)[-*•]\s+(.*)$');
  static final _numberedRe = RegExp(r'^(\s*)(\d+)\.\s+(.*)$');
  static final _hrRe = RegExp(r'^\s*(-{3,}|\*{3,})\s*$');
  static final _inlineRe = RegExp(
    r'(`[^`\n]+`|\*\*[^*\n]+?\*\*|\*[^*\n]+?\*)',
  );

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final baseStyle = TextStyle(
      color: p.text,
      fontSize: 13.5,
      height: 1.5,
    );

    final lines = text.replaceAll('\r\n', '\n').split('\n');
    final widgets = <Widget>[];
    final paraBuf = <String>[];

    void flushParagraph() {
      if (paraBuf.isEmpty) return;
      final joined = paraBuf.join('\n').trim();
      paraBuf.clear();
      if (joined.isEmpty) return;
      widgets.add(
        Padding(
          padding: const EdgeInsets.only(bottom: 8),
          child: SelectableText.rich(
            TextSpan(
              style: baseStyle,
              children: _parseInline(joined, baseStyle, p),
            ),
          ),
        ),
      );
    }

    var i = 0;
    while (i < lines.length) {
      final line = lines[i];
      final trimmed = line.trim();

      // Fenced code block
      if (trimmed.startsWith('```')) {
        flushParagraph();
        final lang = trimmed.substring(3).trim();
        final codeLines = <String>[];
        i++;
        while (i < lines.length && !lines[i].trim().startsWith('```')) {
          codeLines.add(lines[i]);
          i++;
        }
        if (i < lines.length) i++; // skip closing fence
        final code = codeLines.join('\n');
        widgets.add(_CodeBlockBox(code: code, lang: lang));
        continue;
      }

      if (trimmed.isEmpty) {
        flushParagraph();
        i++;
        continue;
      }

      if (_hrRe.hasMatch(trimmed)) {
        flushParagraph();
        widgets.add(Padding(
          padding: const EdgeInsets.symmetric(vertical: 8),
          child: Divider(height: 1, color: p.border),
        ));
        i++;
        continue;
      }

      final hm = _headingRe.firstMatch(trimmed);
      if (hm != null) {
        flushParagraph();
        final level = hm.group(1)!.length;
        final content = hm.group(2)!.trim();
        final hStyle = baseStyle.copyWith(
          fontSize: level == 1 ? 15.5 : (level == 2 ? 14.5 : 13.8),
          fontWeight: FontWeight.w800,
          color: p.text,
          height: 1.35,
        );
        widgets.add(Padding(
          padding: EdgeInsets.only(top: widgets.isEmpty ? 0 : 6, bottom: 6),
          child: SelectableText.rich(
            TextSpan(
              style: hStyle,
              children: _parseInline(content, hStyle, p),
            ),
          ),
        ));
        i++;
        continue;
      }

      final bm = _bulletRe.firstMatch(line);
      if (bm != null) {
        flushParagraph();
        final indent = (bm.group(1)!.length ~/ 2) * 12.0;
        final content = bm.group(2)!.trim();
        widgets.add(Padding(
          padding: EdgeInsets.only(left: indent, bottom: 5),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                margin: const EdgeInsets.only(top: 7.5, right: 8),
                width: 5,
                height: 5,
                decoration: BoxDecoration(
                  color: indent > 0 ? p.muted : Pal.lightBlue,
                  shape: BoxShape.circle,
                ),
              ),
              Expanded(
                child: SelectableText.rich(
                  TextSpan(
                    style: baseStyle,
                    children: _parseInline(content, baseStyle, p),
                  ),
                ),
              ),
            ],
          ),
        ));
        i++;
        continue;
      }

      final nm = _numberedRe.firstMatch(line);
      if (nm != null) {
        flushParagraph();
        final indent = (nm.group(1)!.length ~/ 2) * 12.0;
        final numStr = nm.group(2)!;
        final content = nm.group(3)!.trim();
        widgets.add(Padding(
          padding: EdgeInsets.only(left: indent, bottom: 5),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: 22,
                child: Text(
                  '$numStr.',
                  style: baseStyle.copyWith(
                    color: Pal.lightBlue,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              Expanded(
                child: SelectableText.rich(
                  TextSpan(
                    style: baseStyle,
                    children: _parseInline(content, baseStyle, p),
                  ),
                ),
              ),
            ],
          ),
        ));
        i++;
        continue;
      }

      paraBuf.add(line);
      i++;
    }
    flushParagraph();

    if (widgets.isEmpty) {
      return SelectableText(text, style: baseStyle);
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: widgets,
    );
  }

  List<InlineSpan> _parseInline(String input, TextStyle base, Pal p) {
    final spans = <InlineSpan>[];
    var cursor = 0;
    for (final m in _inlineRe.allMatches(input)) {
      if (m.start > cursor) {
        spans.add(TextSpan(text: input.substring(cursor, m.start)));
      }
      final tok = m.group(0)!;
      if (tok.startsWith('`') && tok.endsWith('`') && tok.length >= 2) {
        final code = tok.substring(1, tok.length - 1);
        spans.add(TextSpan(
          text: ' $code ',
          style: mono.copyWith(
            fontSize: (base.fontSize ?? 13.5) - 1.0,
            color: Pal.lightBlue,
            backgroundColor: p.lowlight,
            fontWeight: FontWeight.w600,
          ),
        ));
      } else if (tok.startsWith('**') && tok.endsWith('**') && tok.length >= 4) {
        final boldText = tok.substring(2, tok.length - 2);
        spans.add(TextSpan(
          text: boldText,
          style: base.copyWith(fontWeight: FontWeight.w700),
        ));
      } else if (tok.startsWith('*') && tok.endsWith('*') && tok.length >= 2) {
        final italicText = tok.substring(1, tok.length - 1);
        spans.add(TextSpan(
          text: italicText,
          style: base.copyWith(fontStyle: FontStyle.italic),
        ));
      } else {
        spans.add(TextSpan(text: tok));
      }
      cursor = m.end;
    }
    if (cursor < input.length) {
      spans.add(TextSpan(text: input.substring(cursor)));
    }
    return spans;
  }
}

class _CodeBlockBox extends StatelessWidget {
  final String code;
  final String lang;
  const _CodeBlockBox({required this.code, required this.lang});

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    return Container(
      width: double.infinity,
      margin: const EdgeInsets.only(top: 2, bottom: 8),
      decoration: BoxDecoration(
        color: p.lowlight,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: p.border),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
            decoration: BoxDecoration(
              border: Border(bottom: BorderSide(color: p.border)),
            ),
            child: Row(
              children: [
                Text(
                  lang.isEmpty ? 'code' : lang,
                  style: mono.copyWith(
                    color: p.muted,
                    fontSize: 11,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const Spacer(),
                InkWell(
                  borderRadius: BorderRadius.circular(4),
                  onTap: () {
                    Clipboard.setData(ClipboardData(text: code));
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(
                        content: Text('Kode disalin'),
                        duration: Duration(seconds: 1),
                      ),
                    );
                  },
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(Icons.copy_rounded, size: 12, color: p.muted),
                      const SizedBox(width: 4),
                      Text(
                        'Salin',
                        style: TextStyle(color: p.muted, fontSize: 11),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.all(10),
            child: SelectableText(
              code,
              style: mono.copyWith(
                color: p.text,
                fontSize: 12,
                height: 1.45,
              ),
            ),
          ),
        ],
      ),
    );
  }
}
