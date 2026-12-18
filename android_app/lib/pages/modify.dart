import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../core.dart';
import '../gemini_rules.dart';
import '../json_code.dart';
import '../main.dart';
import '../rules.dart';
import '../theme.dart';
import '../widgets.dart';

class ModifyPage extends StatefulWidget {
  const ModifyPage({super.key});
  @override
  State<ModifyPage> createState() => _ModifyPageState();
}

class _ModifyPageState extends State<ModifyPage> {
  bool _importing = false;
  bool _exporting = false;
  bool _showJson = false;
  final _jsonCtl = JsonCodeController();

  @override
  void dispose() {
    _jsonCtl.dispose();
    super.dispose();
  }

  void _snack(String msg, {bool err = false}) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(msg),
        backgroundColor: err ? Pal.red : null,
      ),
    );
  }

  Future<void> _import(Core core) async {
    setState(() => _importing = true);
    final r = await core.importRulesFile();
    if (!mounted) return;
    setState(() => _importing = false);
    if (r == null) return;
    final (name, err) = r;
    if (err == null) {
      _jsonCtl.text = core.rulesJson;
      final n = core.rules.length;
      _snack('Imported $n rule${n == 1 ? '' : 's'} from $name');
    } else {
      _snack(name.isEmpty ? err : '$name: $err', err: true);
    }
  }

  Future<void> _export(Core core) async {
    if (core.rules.isEmpty) {
      _snack('Belum ada rule untuk di-export', err: true);
      return;
    }
    setState(() => _exporting = true);
    final r = await core.exportRulesFile();
    if (!mounted) return;
    setState(() => _exporting = false);
    if (r == null) return;
    final (saved, err) = r;
    if (err == null) {
      _snack('Exported ${core.rules.length} rules ke $saved');
    } else {
      _snack(err, err: true);
    }
  }

  Future<void> _askGemini(Core core) async {
    final generated = await showGeminiRuleAssistant(
      context,
      core: core,
      singleRuleMode: false,
    );
    if (generated == null || generated.isEmpty || !mounted) return;
    final next = [
      ...generated.map((r) => r.copy()),
      ...core.rules.map((r) => r.copy()),
    ];
    final err = await core.saveRules(next);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
      _snack('Ditambahkan ${generated.length} rule dari Gemini AI');
    }
  }

  Future<void> _openEditor(Core core, {RuleModel? existing, int? index}) async {
    final draft = existing != null
        ? existing.copy()
        : RuleModel(
            id: core.rules.length + 1,
            enabled: true,
            method: 'GET',
            kind: MatchKind.urlContains,
            action: RuleAction(type: 'Respond'),
          );

    final result = await Navigator.of(context).push<RuleModel>(
      MaterialPageRoute(
        builder: (_) => RuleEditorPage(
          initial: draft,
          isNew: existing == null,
        ),
      ),
    );
    if (result == null || !mounted) return;

    final next = core.rules.map((r) => r.copy()).toList();
    if (index != null && index >= 0 && index < next.length) {
      next[index] = result;
    } else {
      next.insert(0, result);
    }
    final err = await core.saveRules(next);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
      _snack(existing == null ? 'Rule added' : 'Rule saved');
    }
  }

  Future<void> _toggle(Core core, int index, bool enabled) async {
    final err = await core.toggleRule(index, enabled);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
    }
  }

  Future<void> _duplicate(Core core, int index) async {
    final next = core.rules.map((r) => r.copy()).toList();
    final dup = next[index].copy();
    dup.title = dup.title.trim().isEmpty ? '' : '${dup.title.trim()} (copy)';
    next.insert(index + 1, dup);
    final err = await core.saveRules(next);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
      _snack('Rule duplicated');
    }
  }

  Future<void> _move(Core core, int index, int delta) async {
    final target = index + delta;
    if (target < 0 || target >= core.rules.length) return;
    final next = core.rules.map((r) => r.copy()).toList();
    final item = next.removeAt(index);
    next.insert(target, item);
    final err = await core.saveRules(next);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
    }
  }

  Future<void> _delete(Core core, int index) async {
    final name = core.rules[index].displayName;
    final next = core.rules.map((r) => r.copy()).toList()..removeAt(index);
    final err = await core.saveRules(next);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
      _snack('Deleted "$name"');
    }
  }

  Future<void> _confirmClear(Core core) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Clear all rules?'),
        content: Text(
          'Remove all ${core.rules.length} rules? Traffic will pass through unchanged.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: Pal.red),
            onPressed: () => Navigator.pop(c, true),
            child: const Text('Clear all'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    final err = await core.saveRules([]);
    if (err != null) {
      _snack(err, err: true);
    } else {
      _jsonCtl.text = core.rulesJson;
      _snack('All rules cleared');
    }
  }

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final p = Pal.of(context);
    final rules = core.rules;
    final activeCount = rules.where((r) => r.enabled).length;

    return Stack(
      children: [
        ListView(
          padding: const EdgeInsets.fromLTRB(16, 18, 16, 88),
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        'Transform & Mock HTTP',
                        style: TextStyle(
                          fontSize: 24,
                          fontWeight: FontWeight.w800,
                          color: p.text,
                          letterSpacing: -0.5,
                        ),
                      ),
                      const SizedBox(height: 3),
                      Text(
                        'Rules run top to bottom. First enabled match wins.',
                        style: TextStyle(color: p.muted, fontSize: 13),
                      ),
                    ],
                  ),
                ),
              ],
            ),
            const SizedBox(height: 14),

            // Slim primary action bar
            Row(
              children: [
                Expanded(
                  flex: 4,
                  child: SizedBox(
                    height: 36,
                    child: FilledButton.icon(
                      style: FilledButton.styleFrom(
                        padding: const EdgeInsets.symmetric(horizontal: 10),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(8),
                        ),
                        textStyle: const TextStyle(
                            fontSize: 12.5, fontWeight: FontWeight.w700),
                      ),
                      onPressed: () => _openEditor(core),
                      icon: const Icon(Icons.add, size: 17),
                      label: const Text('Add rule'),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  flex: 3,
                  child: SizedBox(
                    height: 36,
                    child: OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(horizontal: 8),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(8),
                        ),
                        textStyle: const TextStyle(
                            fontSize: 12.5, fontWeight: FontWeight.w600),
                      ),
                      onPressed: _importing ? null : () => _import(core),
                      icon: _importing
                          ? const SizedBox(
                              width: 13,
                              height: 13,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : const Icon(Icons.file_open_outlined, size: 15),
                      label: const Text('Import'),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  flex: 3,
                  child: SizedBox(
                    height: 36,
                    child: OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(horizontal: 8),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(8),
                        ),
                        textStyle: const TextStyle(
                            fontSize: 12.5, fontWeight: FontWeight.w600),
                      ),
                      onPressed: (_exporting || rules.isEmpty)
                          ? null
                          : () => _export(core),
                      icon: _exporting
                          ? const SizedBox(
                              width: 13,
                              height: 13,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : const Icon(Icons.file_download_outlined, size: 15),
                      label: const Text('Export'),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 4),
            Row(
              children: [
                TextButton.icon(
                  style: TextButton.styleFrom(
                    padding: const EdgeInsets.symmetric(horizontal: 8),
                    minimumSize: const Size(0, 32),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                  onPressed: () {
                    setState(() {
                      _showJson = !_showJson;
                      if (_showJson) _jsonCtl.text = core.rulesJson;
                    });
                  },
                  icon: Icon(
                    _showJson ? Icons.code_off : Icons.code,
                    size: 15,
                    color: Pal.lightBlue,
                  ),
                  label: Text(
                    _showJson ? 'Hide JSON' : 'Raw JSON',
                    style: const TextStyle(
                        color: Pal.lightBlue, fontSize: 12.5),
                  ),
                ),
                if (rules.isNotEmpty) ...[
                  TextButton.icon(
                    style: TextButton.styleFrom(
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      minimumSize: const Size(0, 32),
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    ),
                    onPressed: () {
                      Clipboard.setData(
                          ClipboardData(text: RuleModel.encodeHtkRules(rules)));
                      _snack('.htkrules JSON copied');
                    },
                    icon: const Icon(Icons.ios_share,
                        size: 15, color: Pal.lightBlue),
                    label: const Text(
                      'Copy .htkrules',
                      style:
                          TextStyle(color: Pal.lightBlue, fontSize: 12.5),
                    ),
                  ),
                  const Spacer(),
                  IconButton(
                    tooltip: 'Clear all rules',
                    visualDensity: VisualDensity.compact,
                    onPressed: () => _confirmClear(core),
                    icon: const Icon(Icons.delete_sweep_outlined,
                        size: 20, color: Pal.red),
                  ),
                ],
              ],
            ),

        const SizedBox(height: 8),
        SectionLabel(
          'RULES ($activeCount active / ${rules.length} total)',
        ),
        const SizedBox(height: 8),

        if (rules.isEmpty)
          Panel(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'No rules yet',
                  style: TextStyle(
                    color: p.text,
                    fontWeight: FontWeight.w700,
                    fontSize: 15,
                  ),
                ),
                const SizedBox(height: 4),
                Text(
                  'Tap "Add rule" to create one visually, or "Import .htkrules" to load rules exported from HTTP Toolkit desktop.',
                  style: TextStyle(color: p.muted, fontSize: 13.5, height: 1.4),
                ),
              ],
            ),
          )
        else
          for (var i = 0; i < rules.length; i++) ...[
            _RuleCard(
              rule: rules[i],
              index: i,
              total: rules.length,
              onToggle: (v) => _toggle(core, i, v),
              onEdit: () => _openEditor(core, existing: rules[i], index: i),
              onDuplicate: () => _duplicate(core, i),
              onMoveUp: i > 0 ? () => _move(core, i, -1) : null,
              onMoveDown: i + 1 < rules.length ? () => _move(core, i, 1) : null,
              onDelete: () => _delete(core, i),
            ),
            const SizedBox(height: 10),
          ],

        if (_showJson) ...[
          const SizedBox(height: 12),
          const SectionLabel('RAW RULES JSON (.HTKRULES OR NATIVE ARRAY)'),
          const SizedBox(height: 8),
          JsonCodeEditor(
            controller: _jsonCtl,
            minLines: 8,
            maxLines: 18,
            hintText: 'Paste an exported .htkrules file or JSON rule array',
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              OutlinedButton.icon(
                onPressed: () async {
                  final d = await Clipboard.getData('text/plain');
                  if (d?.text != null) {
                    setState(() => _jsonCtl.text = d!.text!);
                  }
                },
                icon: const Icon(Icons.content_paste, size: 18),
                label: const Text('Paste'),
              ),
              const Spacer(),
              FilledButton(
                onPressed: () async {
                  final raw = _jsonCtl.text.trim();
                  final err = await core.setRules(raw.isEmpty ? '[]' : raw);
                  if (err != null) {
                    _snack(err, err: true);
                  } else {
                    _jsonCtl.text = core.rulesJson;
                    _snack('Saved and applied');
                  }
                },
                child: const Text('Apply JSON'),
              ),
            ],
          ),
        ],
      ],
        ),
        Positioned(
          right: 16,
          bottom: 16,
          child: Tooltip(
            message: 'Chat dengan AI Gemini',
            child: Material(
              color: Colors.transparent,
              elevation: 6,
              shadowColor: Pal.blue.withValues(alpha: 0.45),
              shape: const CircleBorder(),
              child: InkWell(
                onTap: () => _askGemini(core),
                customBorder: const CircleBorder(),
                child: Ink(
                  width: 54,
                  height: 54,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    gradient: const LinearGradient(
                      colors: [Pal.blue, Pal.pop],
                      begin: Alignment.topLeft,
                      end: Alignment.bottomRight,
                    ),
                    border: Border.all(
                      color: Colors.white.withValues(alpha: 0.22),
                      width: 1,
                    ),
                  ),
                  child: const Icon(
                    Icons.auto_awesome,
                    color: Colors.white,
                    size: 24,
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _RuleCard extends StatelessWidget {
  final RuleModel rule;
  final int index;
  final int total;
  final ValueChanged<bool> onToggle;
  final VoidCallback onEdit;
  final VoidCallback onDuplicate;
  final VoidCallback? onMoveUp;
  final VoidCallback? onMoveDown;
  final VoidCallback onDelete;

  const _RuleCard({
    required this.rule,
    required this.index,
    required this.total,
    required this.onToggle,
    required this.onEdit,
    required this.onDuplicate,
    required this.onMoveUp,
    required this.onMoveDown,
    required this.onDelete,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final problems = rule.problems();
    final enabled = rule.enabled;
    final titleColor = enabled ? p.text : p.muted;
    final actionColor = enabled ? _actionColor(rule.action.type, p) : p.muted;
    final methodColor =
        enabled ? _methodColor(rule.websocket ? 'WS' : rule.method, p) : p.muted;

    return ClipRRect(
      borderRadius: BorderRadius.circular(4),
      child: Material(
        color: p.surface,
        child: InkWell(
          onTap: onEdit,
          child: Container(
            decoration: BoxDecoration(
              border: Border(
                left: BorderSide(
                  color: enabled ? Pal.pop : p.border,
                  width: 3,
                ),
                top: BorderSide(color: p.border, width: 0.7),
                right: BorderSide(color: p.border, width: 0.7),
                bottom: BorderSide(color: p.border, width: 0.7),
              ),
            ),
            padding: const EdgeInsets.fromLTRB(12, 10, 6, 10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  _Chip(
                    label: rule.websocket ? 'WS' : rule.method,
                    color: methodColor,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      rule.displayName,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: titleColor,
                        fontWeight: FontWeight.w700,
                        fontStyle: rule.title.trim().isNotEmpty
                            ? FontStyle.italic
                            : FontStyle.normal,
                        fontSize: 14.5,
                      ),
                    ),
                  ),
                  Switch.adaptive(
                    value: enabled,
                    activeTrackColor: Pal.pop,
                    onChanged: onToggle,
                  ),
                  PopupMenuButton<String>(
                    padding: EdgeInsets.zero,
                    icon: Icon(Icons.more_vert, color: p.muted, size: 20),
                    onSelected: (v) {
                      switch (v) {
                        case 'edit':
                          onEdit();
                          break;
                        case 'dup':
                          onDuplicate();
                          break;
                        case 'up':
                          onMoveUp?.call();
                          break;
                        case 'down':
                          onMoveDown?.call();
                          break;
                        case 'del':
                          onDelete();
                          break;
                      }
                    },
                    itemBuilder: (_) => [
                      const PopupMenuItem(
                        value: 'edit',
                        child: Text('Edit rule'),
                      ),
                      const PopupMenuItem(
                        value: 'dup',
                        child: Text('Duplicate'),
                      ),
                      PopupMenuItem(
                        value: 'up',
                        enabled: onMoveUp != null,
                        child: const Text('Move up (higher priority)'),
                      ),
                      PopupMenuItem(
                        value: 'down',
                        enabled: onMoveDown != null,
                        child: const Text('Move down (lower priority)'),
                      ),
                      const PopupMenuDivider(),
                      const PopupMenuItem(
                        value: 'del',
                        child: Text('Delete', style: TextStyle(color: Pal.red)),
                      ),
                    ],
                  ),
                ],
              ),
              const SizedBox(height: 6),
              Text(
                rule.matchSummary,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: mono.copyWith(color: p.muted, fontSize: 12),
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  if (rule.conditions.isNotEmpty)
                    _Chip(
                      label: '+${rule.conditions.length} condition${rule.conditions.length == 1 ? '' : 's'}',
                      color: p.muted,
                    ),
                  Icon(Icons.arrow_forward, size: 14, color: p.muted),
                  _Chip(
                    label: rule.action.shortSummary,
                    color: actionColor,
                  ),
                  if (problems.isNotEmpty)
                    const _Chip(label: '! check', color: Pal.red),
                ],
              ),
            ],
          ),
          ),
        ),
      ),
    );
  }
}

class _Chip extends StatelessWidget {
  final String label;
  final Color color;
  const _Chip({required this.label, required this.color});

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.16),
        borderRadius: BorderRadius.circular(3),
        border: Border.all(color: color.withValues(alpha: 0.45)),
      ),
      child: Text(
        label,
        style: TextStyle(
          color: color,
          fontSize: 11.5,
          fontWeight: FontWeight.w700,
        ),
      ),
    );
  }
}

Color _methodColor(String m, Pal p) => switch (m) {
      'GET' => Pal.lightBlue,
      'POST' => Pal.green,
      'PUT' || 'PATCH' => Pal.warn,
      'DELETE' => Pal.red,
      'WS' => Pal.lightBlue,
      _ => p.muted,
    };

Color _actionColor(String type, Pal p) => switch (type) {
      'Respond' || 'RespondFile' => Pal.green,
      'Transform' => Pal.lightBlue,
      'Forward' || 'Delay' => Pal.warn,
      'Close' || 'Timeout' => Pal.red,
      _ => p.muted,
    };

// ---------------------------------------------------------------- Visual Rule Editor

class RuleEditorPage extends StatefulWidget {
  final RuleModel initial;
  final bool isNew;

  const RuleEditorPage({
    super.key,
    required this.initial,
    required this.isNew,
  });

  @override
  State<RuleEditorPage> createState() => _RuleEditorPageState();
}

class _RuleEditorPageState extends State<RuleEditorPage> {
  late RuleModel _r;

  late final TextEditingController _titleCtl;
  late final TextEditingController _patternCtl;

  // Respond / RespondFile
  late final TextEditingController _statusCtl;
  late final TextEditingController _headersCtl;
  late final JsonCodeController _bodyCtl;
  late final TextEditingController _filePathCtl;

  // Transform
  late final TextEditingController _reqHeadersCtl;
  late final TextEditingController _reqFindCtl;
  late final TextEditingController _reqReplaceCtl;
  late final JsonCodeController _reqPatchCtl;
  late final TextEditingController _respStatusCtl;
  late final TextEditingController _respHeadersCtl;
  late final TextEditingController _respFindCtl;
  late final TextEditingController _respReplaceCtl;
  late final JsonCodeController _respPatchCtl;

  // Forward & Delay
  late final TextEditingController _forwardCtl;
  late final TextEditingController _delayCtl;

  @override
  void initState() {
    super.initState();
    _r = widget.initial.copy();
    final a = _r.action;
    _titleCtl = TextEditingController(text: _r.title);
    _patternCtl = TextEditingController(text: _r.pattern);
    _statusCtl = TextEditingController(text: '${a.status}');
    _headersCtl = TextEditingController(text: a.headers);
    _bodyCtl = JsonCodeController(text: a.body);
    _filePathCtl = TextEditingController(text: a.path);
    _reqHeadersCtl = TextEditingController(text: a.reqHeaders);
    _reqFindCtl = TextEditingController(text: a.reqFind);
    _reqReplaceCtl = TextEditingController(text: a.reqReplace);
    _reqPatchCtl = JsonCodeController(text: a.reqJsonPatch);
    _respStatusCtl =
        TextEditingController(text: a.respStatus == 0 ? '' : '${a.respStatus}');
    _respHeadersCtl = TextEditingController(text: a.respHeaders);
    _respFindCtl = TextEditingController(text: a.respFind);
    _respReplaceCtl = TextEditingController(text: a.respReplace);
    _respPatchCtl = JsonCodeController(text: a.respJsonPatch);
    _forwardCtl = TextEditingController(text: a.target);
    _delayCtl = TextEditingController(text: '${a.ms}');
  }

  @override
  void dispose() {
    _titleCtl.dispose();
    _patternCtl.dispose();
    _statusCtl.dispose();
    _headersCtl.dispose();
    _bodyCtl.dispose();
    _filePathCtl.dispose();
    _reqHeadersCtl.dispose();
    _reqFindCtl.dispose();
    _reqReplaceCtl.dispose();
    _reqPatchCtl.dispose();
    _respStatusCtl.dispose();
    _respHeadersCtl.dispose();
    _respFindCtl.dispose();
    _respReplaceCtl.dispose();
    _respPatchCtl.dispose();
    _forwardCtl.dispose();
    _delayCtl.dispose();
    super.dispose();
  }

  void _syncFromControllers() {
    _r.title = _titleCtl.text;
    _r.pattern = _patternCtl.text;
    final a = _r.action;
    a.status = int.tryParse(_statusCtl.text.trim()) ?? a.status;
    a.headers = _headersCtl.text;
    a.body = _bodyCtl.text;
    a.path = _filePathCtl.text;
    a.reqHeaders = _reqHeadersCtl.text;
    a.reqFind = _reqFindCtl.text;
    a.reqReplace = _reqReplaceCtl.text;
    a.reqJsonPatch = _reqPatchCtl.text;
    a.respStatus = int.tryParse(_respStatusCtl.text.trim()) ?? 0;
    a.respHeaders = _respHeadersCtl.text;
    a.respFind = _respFindCtl.text;
    a.respReplace = _respReplaceCtl.text;
    a.respJsonPatch = _respPatchCtl.text;
    a.target = _forwardCtl.text;
    a.ms = int.tryParse(_delayCtl.text.trim()) ?? a.ms;
  }

  void _applyFromRule(RuleModel updated) {
    setState(() {
      _r = updated.copy(newId: _r.id);
      final a = _r.action;
      _titleCtl.text = _r.title;
      _patternCtl.text = _r.pattern;
      _statusCtl.text = '${a.status}';
      _headersCtl.text = a.headers;
      _bodyCtl.text = a.body;
      _filePathCtl.text = a.path;
      _reqHeadersCtl.text = a.reqHeaders;
      _reqFindCtl.text = a.reqFind;
      _reqReplaceCtl.text = a.reqReplace;
      _reqPatchCtl.text = a.reqJsonPatch;
      _respStatusCtl.text = a.respStatus == 0 ? '' : '${a.respStatus}';
      _respHeadersCtl.text = a.respHeaders;
      _respFindCtl.text = a.respFind;
      _respReplaceCtl.text = a.respReplace;
      _respPatchCtl.text = a.respJsonPatch;
      _forwardCtl.text = a.target;
      _delayCtl.text = '${a.ms}';
    });
  }

  Future<void> _openGeminiAssistant() async {
    _syncFromControllers();
    final core = CoreScope.of(context);
    final res = await showGeminiRuleAssistant(
      context,
      core: core,
      currentRule: _r.copy(),
      singleRuleMode: true,
    );
    if (res == null || res.isEmpty || !mounted) return;
    _applyFromRule(res.first);
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
          content: Text('Rule diperbarui dari Gemini AI — silakan cek lalu Save')),
    );
  }

  void _save() {
    _syncFromControllers();
    final problems = _r.problems();
    if (problems.isNotEmpty) {
      setState(() {});
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(problems.first),
          backgroundColor: Pal.red,
        ),
      );
      return;
    }
    Navigator.of(context).pop(_r);
  }

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    _syncFromControllers();
    final problems = _r.problems();

    return Scaffold(
      appBar: AppBar(
        backgroundColor: p.surface,
        foregroundColor: p.text,
        elevation: 0,
        title: Text(
          widget.isNew ? 'New rule' : 'Edit rule',
          style: const TextStyle(fontWeight: FontWeight.w700),
        ),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: FilledButton(
              onPressed: _save,
              child: const Text('Save'),
            ),
          ),
        ],
      ),
      floatingActionButton: Tooltip(
        message: 'Edit rule dengan AI Gemini',
        child: Material(
          color: Colors.transparent,
          elevation: 6,
          shadowColor: Pal.blue.withValues(alpha: 0.45),
          shape: const CircleBorder(),
          child: InkWell(
            onTap: _openGeminiAssistant,
            customBorder: const CircleBorder(),
            child: Ink(
              width: 54,
              height: 54,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                gradient: const LinearGradient(
                  colors: [Pal.blue, Pal.pop],
                  begin: Alignment.topLeft,
                  end: Alignment.bottomRight,
                ),
                border: Border.all(
                  color: Colors.white.withValues(alpha: 0.22),
                  width: 1,
                ),
              ),
              child: const Icon(
                Icons.auto_awesome,
                color: Colors.white,
                size: 24,
              ),
            ),
          ),
        ),
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 16, 16, 88),
        children: [
          // Name & Enabled toggle
          Panel(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        'Rule enabled',
                        style: TextStyle(
                          color: p.text,
                          fontWeight: FontWeight.w700,
                          fontSize: 15,
                        ),
                      ),
                    ),
                    Switch.adaptive(
                      value: _r.enabled,
                      activeTrackColor: Pal.pop,
                      onChanged: (v) => setState(() => _r.enabled = v),
                    ),
                  ],
                ),
                const SizedBox(height: 10),
                Text('Name (optional)',
                    style: TextStyle(color: p.muted, fontSize: 12)),
                const SizedBox(height: 6),
                TextField(
                  controller: _titleCtl,
                  style: TextStyle(color: p.text, fontSize: 14),
                  decoration: const InputDecoration(
                    hintText: 'e.g. Mock login or Patch presensi',
                  ),
                ),
              ],
            ),
          ),

          if (problems.isNotEmpty) ...[
            const SizedBox(height: 10),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: Pal.red.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(4),
                border: Border.all(color: Pal.red.withValues(alpha: 0.5)),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final pr in problems)
                    Text('• $pr',
                        style: const TextStyle(color: Pal.red, fontSize: 12.5)),
                ],
              ),
            ),
          ],

          const SizedBox(height: 18),
          _whenPanel(p),
          const SizedBox(height: 18),
          _thenPanel(p),
        ],
      ),
    );
  }

  Widget _whenPanel(Pal p) {
    return Panel(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'WHEN',
            style: TextStyle(
              color: Pal.pop,
              fontSize: 12,
              fontWeight: FontWeight.w800,
              letterSpacing: 1.1,
            ),
          ),
          const SizedBox(height: 10),
          SizedBox(
            width: double.infinity,
            child: SegmentedButton<bool>(
              showSelectedIcon: false,
              style: SegmentedButton.styleFrom(
                selectedBackgroundColor: Pal.pop.withValues(alpha: 0.18),
                selectedForegroundColor: Pal.pop,
                foregroundColor: p.muted,
                side: BorderSide(color: p.border),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(4),
                ),
              ),
              segments: const [
                ButtonSegment(value: false, label: Text('HTTP request')),
                ButtonSegment(value: true, label: Text('WebSocket')),
              ],
              selected: {_r.websocket},
              onSelectionChanged: (v) => setState(() => _r.websocket = v.first),
            ),
          ),
          const SizedBox(height: 12),
          Row(
            children: [
              if (!_r.websocket) ...[
                Expanded(
                  flex: 2,
                  child: DropdownButtonFormField<String>(
                    initialValue: kHttpMethods.contains(_r.method)
                        ? _r.method
                        : 'ANY',
                    isExpanded: true,
                    dropdownColor: p.surface,
                    style: TextStyle(color: p.text, fontSize: 14),
                    decoration: const InputDecoration(labelText: 'Method'),
                    items: [
                      for (final m in kHttpMethods)
                        DropdownMenuItem(
                          value: m,
                          child: Text(
                            m == 'ANY' ? 'Any requests' : '$m requests',
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                    ],
                    onChanged: (v) {
                      if (v != null) setState(() => _r.method = v);
                    },
                  ),
                ),
                const SizedBox(width: 10),
              ],
              Expanded(
                flex: 3,
                child: DropdownButtonFormField<MatchKind>(
                  initialValue: _r.kind,
                  isExpanded: true,
                  dropdownColor: p.surface,
                  style: TextStyle(color: p.text, fontSize: 14),
                  decoration: const InputDecoration(labelText: 'URL matcher'),
                  items: [
                    for (final k in MatchKind.values)
                      DropdownMenuItem(
                        value: k,
                        child: Text(k.label, overflow: TextOverflow.ellipsis),
                      ),
                  ],
                  onChanged: (v) {
                    if (v != null) setState(() => _r.kind = v);
                  },
                ),
              ),
            ],
          ),
          if (_r.kind != MatchKind.anything) ...[
            const SizedBox(height: 10),
            TextField(
              controller: _patternCtl,
              style: mono.copyWith(color: p.text),
              decoration: InputDecoration(
                hintText: _r.kind.hint,
                labelText: 'Pattern',
              ),
              onChanged: (_) => setState(() {}),
            ),
          ],

          // Extra conditions
          if (_r.conditions.isNotEmpty) ...[
            const SizedBox(height: 14),
            Divider(color: p.border, height: 1),
          ],
          for (var i = 0; i < _r.conditions.length; i++) ...[
            const SizedBox(height: 12),
            _conditionCard(p, i, _r.conditions[i]),
          ],
          const SizedBox(height: 10),
          PopupMenuButton<String>(
            onSelected: (type) {
              setState(() {
                _r.conditions.add(RuleCondition(
                  type: type,
                  json: (type == 'JsonBody' || type == 'JsonBodyExact')
                      ? '{\n  "key": "value"\n}'
                      : '',
                ));
              });
            },
            itemBuilder: (_) => [
              for (final t in RuleCondition.allTypes)
                PopupMenuItem(
                  value: t,
                  child: Text(RuleCondition.labelFor(t)),
                ),
            ],
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
              decoration: BoxDecoration(
                color: Pal.lightBlue.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(4),
                border: Border.all(
                  color: Pal.lightBlue.withValues(alpha: 0.4),
                ),
              ),
              child: const Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(Icons.add, size: 16, color: Pal.lightBlue),
                  SizedBox(width: 6),
                  Text(
                    'Add another matcher',
                    style: TextStyle(
                      color: Pal.lightBlue,
                      fontWeight: FontWeight.w700,
                      fontSize: 13,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _conditionCard(Pal p, int idx, RuleCondition c) {
    return Container(
      key: ValueKey('cond_$idx'),
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: p.lowlight,
        borderRadius: BorderRadius.circular(4),
        border: Border.all(color: p.border),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Text('and ',
                  style: TextStyle(
                      color: p.muted,
                      fontStyle: FontStyle.italic,
                      fontSize: 12.5)),
              Expanded(
                child: Text(
                  c.label,
                  style: TextStyle(
                    color: p.text,
                    fontWeight: FontWeight.w700,
                    fontSize: 13,
                  ),
                ),
              ),
              IconButton(
                visualDensity: VisualDensity.compact,
                tooltip: 'Remove condition',
                onPressed: () => setState(() => _r.conditions.removeAt(idx)),
                icon: Icon(Icons.close, size: 18, color: p.muted),
              ),
            ],
          ),
          const SizedBox(height: 6),
          switch (c.type) {
            'Header' => Row(
                children: [
                  Expanded(
                    child: TextFormField(
                      initialValue: c.name,
                      style: mono.copyWith(color: p.text),
                      decoration:
                          const InputDecoration(hintText: 'Header name'),
                      onChanged: (v) => c.name = v,
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: TextFormField(
                      initialValue: c.value,
                      style: mono.copyWith(color: p.text),
                      decoration: const InputDecoration(hintText: 'contains'),
                      onChanged: (v) => c.value = v,
                    ),
                  ),
                ],
              ),
            'Query' => Row(
                children: [
                  Expanded(
                    child: TextFormField(
                      initialValue: c.name,
                      style: mono.copyWith(color: p.text),
                      decoration: const InputDecoration(hintText: 'param'),
                      onChanged: (v) => c.name = v,
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: TextFormField(
                      initialValue: c.value,
                      style: mono.copyWith(color: p.text),
                      decoration: const InputDecoration(hintText: 'value'),
                      onChanged: (v) => c.value = v,
                    ),
                  ),
                ],
              ),
            'ExactQuery' => TextFormField(
                initialValue: c.query,
                style: mono.copyWith(color: p.text),
                decoration:
                    const InputDecoration(hintText: 'foo=bar&baz=1'),
                onChanged: (v) => c.query = v,
              ),
            'ExactBody' => TextFormField(
                initialValue: c.text,
                minLines: 2,
                maxLines: 6,
                style: mono.copyWith(color: p.text),
                decoration:
                    const InputDecoration(hintText: 'exact request body text'),
                onChanged: (v) => c.text = v,
              ),
            'BodyContains' => TextFormField(
                initialValue: c.text,
                style: mono.copyWith(color: p.text),
                decoration:
                    const InputDecoration(hintText: 'text in request body'),
                onChanged: (v) => c.text = v,
              ),
            'BodyRegex' => TextFormField(
                initialValue: c.pattern,
                style: mono.copyWith(color: p.text),
                decoration:
                    const InputDecoration(hintText: r'"userId":\s*\d+'),
                onChanged: (v) => c.pattern = v,
              ),
            'JsonBody' || 'JsonBodyExact' => Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  _JsonConditionEditor(
                    initialText: c.json,
                    hintText: '{\n  "niplama": "201800378"\n}',
                    onChanged: (v) => c.json = v,
                  ),
                  const SizedBox(height: 6),
                  Text(
                    c.type == 'JsonBodyExact'
                        ? 'Matches only when the entire request JSON equals this value.'
                        : 'Matches when the request JSON includes these fields and values.',
                    style: TextStyle(color: p.muted, fontSize: 11.5),
                  ),
                ],
              ),
            'Protocol' => SegmentedButton<bool>(
                showSelectedIcon: false,
                segments: const [
                  ButtonSegment(value: true, label: Text('HTTPS')),
                  ButtonSegment(value: false, label: Text('Plain HTTP')),
                ],
                selected: {c.https},
                onSelectionChanged: (v) => setState(() => c.https = v.first),
              ),
            'Port' => TextFormField(
                initialValue: '${c.port}',
                keyboardType: TextInputType.number,
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                style: mono.copyWith(color: p.text),
                decoration: const InputDecoration(hintText: '443'),
                onChanged: (v) => c.port = int.tryParse(v) ?? c.port,
              ),
            _ => const SizedBox.shrink(),
          },
        ],
      ),
    );
  }

  Widget _thenPanel(Pal p) {
    final a = _r.action;
    final currentType = RuleAction.editableTypes.contains(a.type)
        ? a.type
        : RuleAction.editableTypes.first;

    return Panel(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'THEN',
            style: TextStyle(
              color: Pal.lightBlue,
              fontSize: 12,
              fontWeight: FontWeight.w800,
              letterSpacing: 1.1,
            ),
          ),
          const SizedBox(height: 10),
          DropdownButtonFormField<String>(
            initialValue: currentType,
            isExpanded: true,
            dropdownColor: p.surface,
            style: TextStyle(color: p.text, fontSize: 14),
            decoration: const InputDecoration(labelText: 'Action'),
            items: [
              for (final t in RuleAction.editableTypes)
                DropdownMenuItem(
                  value: t,
                  child: Text(
                    RuleAction.labelFor(t),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
            ],
            onChanged: (v) {
              if (v != null) setState(() => _r.action.type = v);
            },
          ),
          const SizedBox(height: 14),
          _actionFields(p),
        ],
      ),
    );
  }

  Widget _actionFields(Pal p) {
    final a = _r.action;
    switch (a.type) {
      case 'Respond':
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              controller: _statusCtl,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(
                labelText: 'HTTP status code',
                hintText: '200',
              ),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: _headersCtl,
              minLines: 2,
              maxLines: 5,
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(
                labelText: 'Headers (Name: value, one per line)',
                hintText: 'Content-Type: application/json',
              ),
            ),
            const SizedBox(height: 10),
            Text('Body', style: TextStyle(color: p.muted, fontSize: 12)),
            const SizedBox(height: 6),
            JsonCodeEditor(
              controller: _bodyCtl,
              minLines: 4,
              maxLines: 12,
              hintText: '{\n  "ok": true\n}',
              onChanged: () => setState(() {}),
            ),
          ],
        );

      case 'RespondFile':
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              controller: _statusCtl,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(labelText: 'HTTP status code'),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: _filePathCtl,
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(
                labelText: 'File path on device',
                hintText: '/sdcard/Download/mock.json',
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: _headersCtl,
              minLines: 2,
              maxLines: 4,
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(
                labelText: 'Extra headers (optional)',
              ),
            ),
          ],
        );

      case 'Transform':
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Anything left empty is left alone.',
              style: TextStyle(color: p.muted, fontSize: 12),
            ),
            const SizedBox(height: 10),
            _sectionBox(
              p,
              title: 'REQUEST — BEFORE IT IS SENT',
              children: [
                TextField(
                  controller: _reqHeadersCtl,
                  minLines: 2,
                  maxLines: 4,
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Headers (Name: value sets, -Name removes)',
                    hintText: 'Authorization: Bearer ...\n-Cookie',
                  ),
                ),
                const SizedBox(height: 10),
                Text('JSON REQUEST BODY PATCH (RFC 6902)',
                    style: TextStyle(
                        color: p.muted,
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 0.6)),
                const SizedBox(height: 6),
                JsonCodeEditor(
                  controller: _reqPatchCtl,
                  minLines: 4,
                  maxLines: 14,
                  hintText:
                      '[\n  {\n    "op": "replace",\n    "path": "/is_fake_gps",\n    "value": false\n  }\n]',
                  onChanged: () => setState(() {}),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: _reqFindCtl,
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Body find (optional)',
                  ),
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: _reqReplaceCtl,
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Body replace',
                  ),
                ),
                CheckboxListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  value: a.reqRegex,
                  title: Text('Use regex for request find/replace',
                      style: TextStyle(color: p.muted, fontSize: 12.5)),
                  onChanged: (v) => setState(() => a.reqRegex = v ?? false),
                ),
              ],
            ),
            const SizedBox(height: 12),
            _sectionBox(
              p,
              title: 'RESPONSE — BEFORE IT IS RETURNED',
              children: [
                TextField(
                  controller: _respStatusCtl,
                  keyboardType: TextInputType.number,
                  inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Replace status code (leave empty to keep real)',
                    hintText: '201',
                  ),
                  onChanged: (_) => setState(() {}),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: _respHeadersCtl,
                  minLines: 2,
                  maxLines: 4,
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Headers (Name: value sets, -Name removes)',
                    hintText: 'Access-Control-Allow-Origin: *',
                  ),
                ),
                const SizedBox(height: 10),
                Text('JSON RESPONSE BODY PATCH (RFC 6902)',
                    style: TextStyle(
                        color: p.muted,
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 0.6)),
                const SizedBox(height: 6),
                JsonCodeEditor(
                  controller: _respPatchCtl,
                  minLines: 4,
                  maxLines: 14,
                  hintText:
                      '[\n  {\n    "op": "replace",\n    "path": "/status",\n    "value": "ok"\n  }\n]',
                  onChanged: () => setState(() {}),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: _respFindCtl,
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Body find (optional)',
                  ),
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: _respReplaceCtl,
                  style: mono.copyWith(color: p.text),
                  decoration: const InputDecoration(
                    labelText: 'Body replace',
                  ),
                ),
                CheckboxListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  value: a.respRegex,
                  title: Text('Use regex for response find/replace',
                      style: TextStyle(color: p.muted, fontSize: 12.5)),
                  onChanged: (v) => setState(() => a.respRegex = v ?? false),
                ),
              ],
            ),
          ],
        );

      case 'Forward':
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              controller: _forwardCtl,
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(
                labelText: 'Forward to host / URL',
                hintText: 'https://staging.example.com',
              ),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: 6),
            Text(
              'Scheme, host and port change; the path and query stay the same.',
              style: TextStyle(color: p.muted, fontSize: 12),
            ),
          ],
        );

      case 'Delay':
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              controller: _delayCtl,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              style: mono.copyWith(color: p.text),
              decoration: const InputDecoration(
                labelText: 'Delay in milliseconds',
                hintText: '1000',
              ),
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: [
                for (final ms in [500, 1000, 3000, 10000])
                  ActionChip(
                    label: Text('${ms / 1000}s'),
                    onPressed: () {
                      _delayCtl.text = '$ms';
                      setState(() {});
                    },
                  ),
              ],
            ),
          ],
        );

      case 'Close':
        return Text(
          'The connection is closed immediately, with no response.',
          style: TextStyle(color: p.muted, fontSize: 13),
        );

      case 'Timeout':
        return Text(
          'The connection is held open with no response (up to 5 minutes).',
          style: TextStyle(color: p.muted, fontSize: 13),
        );

      default:
        return Text(
          'Sent to the real server unchanged. Useful above broader rules to carve out exceptions.',
          style: TextStyle(color: p.muted, fontSize: 13),
        );
    }
  }

  Widget _sectionBox(Pal p, {required String title, required List<Widget> children}) {
    return Material(
      color: p.lowlight,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(4),
        side: BorderSide(color: p.border),
      ),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              title,
              style: TextStyle(
                color: p.muted,
                fontSize: 11,
                fontWeight: FontWeight.w800,
                letterSpacing: 0.9,
              ),
            ),
            const SizedBox(height: 10),
            ...children,
          ],
        ),
      ),
    );
  }
}

class _JsonConditionEditor extends StatefulWidget {
  final String initialText;
  final String hintText;
  final ValueChanged<String> onChanged;

  const _JsonConditionEditor({
    required this.initialText,
    required this.hintText,
    required this.onChanged,
  });

  @override
  State<_JsonConditionEditor> createState() => _JsonConditionEditorState();
}

class _JsonConditionEditorState extends State<_JsonConditionEditor> {
  late final JsonCodeController _ctl;

  @override
  void initState() {
    super.initState();
    _ctl = JsonCodeController(text: widget.initialText);
  }

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return JsonCodeEditor(
      controller: _ctl,
      minLines: 3,
      maxLines: 8,
      hintText: widget.hintText,
      onChanged: () => widget.onChanged(_ctl.text),
    );
  }
}
