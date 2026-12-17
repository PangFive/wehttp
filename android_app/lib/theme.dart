import 'package:flutter/material.dart';

/// Palette taken from httptoolkit-ui/src/styles.ts, same tokens as the desktop app.
class Pal {
  final Color bg, surface, lowlight, input, text, muted, border;
  final bool dark;
  const Pal({
    required this.bg,
    required this.surface,
    required this.lowlight,
    required this.input,
    required this.text,
    required this.muted,
    required this.border,
    required this.dark,
  });

  static const pop = Color(0xFFE1421F);
  static const blue = Color(0xFF2D4CBD);
  static const lightBlue = Color(0xFF6284FA);
  static const green = Color(0xFF4CAF7D);
  static const warn = Color(0xFFF1971F);
  static const red = Color(0xFFCE3939);

  static const darkPal = Pal(
    bg: Color(0xFF1E2028),
    surface: Color(0xFF32343B),
    lowlight: Color(0xFF25262E),
    input: Color(0xFF16181E),
    text: Color(0xFFFFFFFF),
    muted: Color(0xFF9A9DA8),
    border: Color(0xFF3F424B),
    dark: true,
  );

  static const lightPal = Pal(
    bg: Color(0xFFE4E8ED),
    surface: Color(0xFFFAFAFA),
    lowlight: Color(0xFFD8E2E6),
    input: Color(0xFFFFFFFF),
    text: Color(0xFF1E2028),
    muted: Color(0xFF53565E),
    border: Color(0xFFC8CDD4),
    dark: false,
  );

  static Pal of(BuildContext c) =>
      Theme.of(c).brightness == Brightness.dark ? darkPal : lightPal;

  ThemeData toTheme() {
    final scheme = ColorScheme(
      brightness: dark ? Brightness.dark : Brightness.light,
      primary: pop,
      onPrimary: Colors.white,
      secondary: lightBlue,
      onSecondary: Colors.white,
      error: red,
      onError: Colors.white,
      surface: surface,
      onSurface: text,
    );
    return ThemeData(
      useMaterial3: true,
      colorScheme: scheme,
      scaffoldBackgroundColor: bg,
      dividerColor: border,
      appBarTheme: AppBarTheme(
        backgroundColor: bg,
        foregroundColor: text,
        elevation: 0,
        scrolledUnderElevation: 0,
        titleTextStyle: TextStyle(
            color: text, fontSize: 22, fontWeight: FontWeight.w700),
      ),
      cardTheme: CardThemeData(
        color: surface,
        elevation: 0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(4)),
      ),
      navigationBarTheme: NavigationBarThemeData(
        backgroundColor: surface,
        indicatorColor: pop.withValues(alpha: 0.18),
        labelTextStyle: WidgetStateProperty.resolveWith((s) => TextStyle(
            fontSize: 12,
            fontWeight: FontWeight.w600,
            color: s.contains(WidgetState.selected) ? pop : muted)),
        iconTheme: WidgetStateProperty.resolveWith((s) => IconThemeData(
            color: s.contains(WidgetState.selected) ? pop : muted)),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: input,
        isDense: true,
        border: OutlineInputBorder(
            borderRadius: BorderRadius.circular(4),
            borderSide: BorderSide(color: border)),
        enabledBorder: OutlineInputBorder(
            borderRadius: BorderRadius.circular(4),
            borderSide: BorderSide(color: border)),
        focusedBorder: OutlineInputBorder(
            borderRadius: BorderRadius.circular(4),
            borderSide: const BorderSide(color: lightBlue, width: 1.5)),
        hintStyle: TextStyle(color: muted),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: blue,
          foregroundColor: Colors.white,
          minimumSize: const Size(48, 44),
          shape:
              RoundedRectangleBorder(borderRadius: BorderRadius.circular(4)),
          textStyle: const TextStyle(fontWeight: FontWeight.w700),
        ),
      ),
      textTheme: TextTheme(
        bodyMedium: TextStyle(color: text, fontSize: 14),
        bodySmall: TextStyle(color: muted, fontSize: 12),
      ),
    );
  }
}

/// HTTP Toolkit method colours.
Color methodColor(String m) {
  switch (m.toUpperCase()) {
    case 'GET':
      return const Color(0xFF4CAF7D);
    case 'POST':
      return const Color(0xFFFF8C38);
    case 'PUT':
      return const Color(0xFFDDB12A);
    case 'PATCH':
      return const Color(0xFFDD3A96);
    case 'DELETE':
      return const Color(0xFFCE3939);
    case 'HEAD':
      return const Color(0xFF5A80CC);
    case 'OPTIONS':
      return const Color(0xFF2FB4E0);
    default:
      return const Color(0xFF9A9DA8);
  }
}

Color statusColor(int? s) {
  if (s == null) return const Color(0xFF9A9DA8);
  if (s < 300) return Pal.green;
  if (s < 400) return Pal.lightBlue;
  if (s < 500) return Pal.warn;
  return Pal.red;
}

const mono = TextStyle(fontFamily: 'monospace', fontSize: 12.5, height: 1.35);
