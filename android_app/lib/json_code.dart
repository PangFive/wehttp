import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'theme.dart';

/// Palette inspired by HTTP Toolkit's Monaco JSON editor.
class _JsonColors {
  final Color key, string, number, keyword, punct, gutterBg, gutterText, border;
  const _JsonColors({
    required this.key,
    required this.string,
    required this.number,
    required this.keyword,
    required this.punct,
    required this.gutterBg,
    required this.gutterText,
    required this.border,
  });

  static const dark = _JsonColors(
    key: Color(0xFF9CDCFE),
    string: Color(0xFFCE9178),
    number: Color(0xFFB5CEA8),
    keyword: Color(0xFFD16969),
    punct: Color(0xFFD4D4D4),
    gutterBg: Color(0xFF14161C),
    gutterText: Color(0xFF6B7080),
    border: Color(0xFF2D303A),
  );

  static const light = _JsonColors(
    key: Color(0xFF0451A5),
    string: Color(0xFFA31515),
    number: Color(0xFF098658),
    keyword: Color(0xFF0000FF),
    punct: Color(0xFF333333),
    gutterBg: Color(0xFFEBEFF5),
    gutterText: Color(0xFF7B8190),
    border: Color(0xFFD0D5DD),
  );
}

/// Fast single-pass JSON syntax highlighter returning a [TextSpan].
TextSpan buildJsonHighlightSpan(
  String text, {
  required bool dark,
  TextStyle? baseStyle,
}) {
  final c = dark ? _JsonColors.dark : _JsonColors.light;
  final base = (baseStyle ?? mono).copyWith(color: c.punct, height: 1.45);
  if (text.isEmpty) return TextSpan(text: '', style: base);

  // Guard very huge payloads from slow per-token spans.
  if (text.length > 120000) {
    return TextSpan(text: text, style: base);
  }

  final spans = <TextSpan>[];
  final n = text.length;
  var i = 0;

  while (i < n) {
    final ch = text.codeUnitAt(i);

    // Whitespace
    if (ch == 32 || ch == 9 || ch == 10 || ch == 13) {
      final start = i;
      while (i < n) {
        final c0 = text.codeUnitAt(i);
        if (c0 != 32 && c0 != 9 && c0 != 10 && c0 != 13) break;
        i++;
      }
      spans.add(TextSpan(text: text.substring(start, i), style: base));
      continue;
    }

    // String literal (either object key or string value)
    if (ch == 34) {
      final start = i;
      i++;
      while (i < n) {
        final c0 = text.codeUnitAt(i);
        if (c0 == 92) {
          i += (i + 1 < n) ? 2 : 1;
          continue;
        }
        if (c0 == 34) {
          i++;
          break;
        }
        i++;
      }
      // Look ahead past whitespace to see if followed by ':' => JSON key
      var j = i;
      while (j < n) {
        final c0 = text.codeUnitAt(j);
        if (c0 != 32 && c0 != 9 && c0 != 10 && c0 != 13) break;
        j++;
      }
      final isKey = j < n && text.codeUnitAt(j) == 58;
      spans.add(TextSpan(
        text: text.substring(start, i),
        style: base.copyWith(color: isKey ? c.key : c.string),
      ));
      continue;
    }

    // Number literal
    if ((ch >= 48 && ch <= 57) || ch == 45) {
      final start = i;
      i++;
      while (i < n) {
        final c0 = text.codeUnitAt(i);
        final ok = (c0 >= 48 && c0 <= 57) ||
            c0 == 46 ||
            c0 == 101 ||
            c0 == 69 ||
            c0 == 43 ||
            c0 == 45;
        if (!ok) break;
        i++;
      }
      spans.add(TextSpan(
        text: text.substring(start, i),
        style: base.copyWith(color: c.number),
      ));
      continue;
    }

    // Keywords: true, false, null
    if (ch == 116 || ch == 102 || ch == 110) {
      String? kw;
      if (text.startsWith('true', i)) {
        kw = 'true';
      } else if (text.startsWith('false', i)) {
        kw = 'false';
      } else if (text.startsWith('null', i)) {
        kw = 'null';
      }
      if (kw != null) {
        spans.add(TextSpan(
          text: kw,
          style: base.copyWith(color: c.keyword),
        ));
        i += kw.length;
        continue;
      }
    }

    // Punctuation or other single char
    final start = i;
    i++;
    while (i < n) {
      final c0 = text.codeUnitAt(i);
      if (c0 == 34 ||
          c0 == 32 ||
          c0 == 9 ||
          c0 == 10 ||
          c0 == 13 ||
          (c0 >= 48 && c0 <= 57) ||
          c0 == 45 ||
          c0 == 116 ||
          c0 == 102 ||
          c0 == 110) {
        break;
      }
      i++;
    }
    spans.add(TextSpan(text: text.substring(start, i), style: base));
  }

  return TextSpan(style: base, children: spans);
}

/// A [TextEditingController] that live-highlights JSON tokens as you type.
class JsonCodeController extends TextEditingController {
  JsonCodeController({super.text});

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    return buildJsonHighlightSpan(text, dark: dark, baseStyle: style);
  }
}

/// Editable Monaco-style JSON code editor with line numbers and syntax colors.
class JsonCodeEditor extends StatefulWidget {
  final JsonCodeController controller;
  final String? hintText;
  final int minLines;
  final int maxLines;
  final VoidCallback? onChanged;

  const JsonCodeEditor({
    super.key,
    required this.controller,
    this.hintText,
    this.minLines = 3,
    this.maxLines = 14,
    this.onChanged,
  });

  @override
  State<JsonCodeEditor> createState() => _JsonCodeEditorState();
}

class _JsonCodeEditorState extends State<JsonCodeEditor> {
  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_onText);
  }

  @override
  void didUpdateWidget(covariant JsonCodeEditor oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_onText);
      widget.controller.addListener(_onText);
    }
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onText);
    super.dispose();
  }

  void _onText() {
    if (mounted) setState(() {});
  }

  void _format() {
    final raw = widget.controller.text.trim();
    if (raw.isEmpty) return;
    try {
      final parsed = jsonDecode(raw);
      widget.controller.text = const JsonEncoder.withIndent('  ').convert(parsed);
      widget.onChanged?.call();
    } catch (_) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('Invalid JSON — cannot format'),
          backgroundColor: Pal.red,
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final c = p.dark ? _JsonColors.dark : _JsonColors.light;
    final lines = '\n'.allMatches(widget.controller.text).length + 1;
    final shownLines = lines < widget.minLines ? widget.minLines : lines;
    final gutterWidth = shownLines >= 100 ? 40.0 : 32.0;
    const codeStyle = TextStyle(
      fontFamily: 'monospace',
      fontSize: 12.5,
      height: 1.45,
    );

    return Container(
      decoration: BoxDecoration(
        color: p.input,
        borderRadius: BorderRadius.circular(4),
        border: Border.all(color: c.border),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            height: 28,
            padding: const EdgeInsets.symmetric(horizontal: 8),
            decoration: BoxDecoration(
              color: c.gutterBg,
              border: Border(bottom: BorderSide(color: c.border)),
            ),
            child: Row(
              children: [
                Text(
                  'JSON',
                  style: TextStyle(
                    color: c.gutterText,
                    fontSize: 10.5,
                    fontWeight: FontWeight.w800,
                    letterSpacing: 0.8,
                  ),
                ),
                const Spacer(),
                InkWell(
                  onTap: _format,
                  child: const Padding(
                    padding: EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                    child: Text(
                      'Format',
                      style: TextStyle(
                        color: Pal.lightBlue,
                        fontSize: 11.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
                InkWell(
                  onTap: () {
                    Clipboard.setData(
                      ClipboardData(text: widget.controller.text),
                    );
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(content: Text('JSON copied')),
                    );
                  },
                  child: const Padding(
                    padding: EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                    child: Text(
                      'Copy',
                      style: TextStyle(
                        color: Pal.lightBlue,
                        fontSize: 11.5,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
          ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight: widget.maxLines * 20.0 + 16,
            ),
            child: SingleChildScrollView(
              child: IntrinsicHeight(
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Container(
                      width: gutterWidth,
                      padding: const EdgeInsets.fromLTRB(4, 10, 6, 10),
                      decoration: BoxDecoration(
                        color: c.gutterBg,
                        border: Border(right: BorderSide(color: c.border)),
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.end,
                        children: [
                          for (var i = 1; i <= shownLines; i++)
                            Text(
                              '$i',
                              style: codeStyle.copyWith(color: c.gutterText),
                            ),
                        ],
                      ),
                    ),
                    Expanded(
                      child: TextField(
                        controller: widget.controller,
                        minLines: widget.minLines,
                        maxLines: null,
                        keyboardType: TextInputType.multiline,
                        autocorrect: false,
                        enableSuggestions: false,
                        style: codeStyle,
                        cursorColor: Pal.pop,
                        decoration: InputDecoration(
                          isDense: true,
                          filled: false,
                          border: InputBorder.none,
                          enabledBorder: InputBorder.none,
                          focusedBorder: InputBorder.none,
                          contentPadding: const EdgeInsets.all(10),
                          hintText: widget.hintText,
                          hintStyle: codeStyle.copyWith(color: p.muted),
                        ),
                        onChanged: (_) => widget.onChanged?.call(),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Read-only Monaco-style JSON viewer with line numbers and syntax colors.
class JsonCodeView extends StatelessWidget {
  final String text;
  final double maxHeight;

  const JsonCodeView({
    super.key,
    required this.text,
    this.maxHeight = 420,
  });

  @override
  Widget build(BuildContext context) {
    final p = Pal.of(context);
    final c = p.dark ? _JsonColors.dark : _JsonColors.light;
    final display = text.length > 200000
        ? '${text.substring(0, 200000)}\n… truncated'
        : text;
    final lineCount = '\n'.allMatches(display).length + 1;
    final gutterWidth = lineCount >= 1000
        ? 46.0
        : lineCount >= 100
            ? 38.0
            : 30.0;
    const codeStyle = TextStyle(
      fontFamily: 'monospace',
      fontSize: 12.5,
      height: 1.45,
    );

    return Container(
      width: double.infinity,
      constraints: BoxConstraints(maxHeight: maxHeight),
      decoration: BoxDecoration(
        color: p.input,
        borderRadius: BorderRadius.circular(4),
        border: Border.all(color: c.border),
      ),
      clipBehavior: Clip.antiAlias,
      child: SingleChildScrollView(
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: IntrinsicHeight(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Container(
                  width: gutterWidth,
                  padding: const EdgeInsets.fromLTRB(4, 10, 6, 10),
                  decoration: BoxDecoration(
                    color: c.gutterBg,
                    border: Border(right: BorderSide(color: c.border)),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: [
                      for (var i = 1; i <= lineCount; i++)
                        Text(
                          '$i',
                          style: codeStyle.copyWith(color: c.gutterText),
                        ),
                    ],
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.all(10),
                  child: SelectableText.rich(
                    buildJsonHighlightSpan(
                      display,
                      dark: p.dark,
                      baseStyle: codeStyle,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
