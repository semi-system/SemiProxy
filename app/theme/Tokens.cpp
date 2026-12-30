#include "Tokens.h"

#include "SemiStyle.h"

#include <QApplication>
#include <QFontDatabase>
#include <QPalette>
#include <QSettings>
#include <QToolTip>

using namespace Qt::StringLiterals;

static Tokens current;
static Theme currentName = Theme::Graphite;

// From docs/design/ui-directions.html. Where text was hard to read there, it is a little lighter or darker here.
static Tokens colorsOf(Theme theme)
{
    Tokens t;
    if (theme == Theme::Graphite) {
        t.bg = u"#1b1d21"_s;
        t.panel = u"#22252a"_s;
        t.raise = u"#2c3037"_s;
        t.line = u"#353a42"_s;
        t.ink = u"#e4e6ea"_s;
        t.dim = u"#a3aab5"_s;
        t.accent = u"#9aa8ff"_s;
        t.onAccent = u"#14172b"_s;
        t.sel = u"#323a5c"_s;
        t.s2 = u"#7fcf9a"_s;
        t.s3 = u"#7fb8ee"_s;
        t.s4 = u"#e9b862"_s;
        t.s5 = u"#f5978f"_s;
        t.key = u"#9aa8ff"_s;
        t.str = u"#a8d3a0"_s;
        t.num = u"#e9b862"_s;
    } else {
        t.bg = u"#e9edf0"_s;
        t.panel = u"#fbfcfd"_s;
        t.raise = u"#eff3f5"_s;
        t.line = u"#d3dae0"_s;
        t.ink = u"#1a2530"_s;
        t.dim = u"#55616e"_s;
        t.accent = u"#0b6b70"_s;
        t.onAccent = u"#ffffff"_s;
        t.sel = u"#d2e8e8"_s;
        t.s2 = u"#1a723e"_s;
        t.s3 = u"#1f63ad"_s;
        t.s4 = u"#8a5200"_s;
        t.s5 = u"#b62a22"_s;
        t.key = u"#0b6b70"_s;
        t.str = u"#37702f"_s;
        t.num = u"#8a5200"_s;
    }
    return t;
}

static void loadFonts()
{
    static const bool once = [] {
        for (const auto &name : {u"JetBrainsMono-Regular"_s, u"JetBrainsMono-Bold"_s, u"Inter-Regular"_s, u"Inter-SemiBold"_s})
            QFontDatabase::addApplicationFont(u":/fonts/"_s + name + u".ttf"_s);
        return true;
    }();
    Q_UNUSED(once)
}

const Tokens &tokens()
{
    return current;
}

Theme currentTheme()
{
    return currentName;
}

ThemeNotifier *themeNotifier()
{
    static ThemeNotifier notifier;
    return &notifier;
}

void applyTheme(QApplication &app, Theme theme)
{
    loadFonts();
    currentName = theme;
    current = colorsOf(theme);
#ifdef Q_OS_WIN
    current.ui = QFont(u"Segoe UI"_s);
#else
    current.ui = QFont(u"Inter"_s);
#endif
    // In pixels, as everything else here, so that text and boxes grow together.
    current.ui.setPixelSize(13);
    current.mono = QFont(u"JetBrains Mono"_s);
    current.mono.setPixelSize(13);
    current.mono.setStyleHint(QFont::Monospace);
    // Characters that turn into one another would hide what was really sent.
    current.mono.setFeature("liga", 0);
    current.mono.setFeature("calt", 0);

    const Tokens &t = current;
    QPalette palette;
    palette.setColor(QPalette::Window, t.bg);
    palette.setColor(QPalette::WindowText, t.ink);
    palette.setColor(QPalette::Base, t.panel);
    palette.setColor(QPalette::AlternateBase, t.raise);
    palette.setColor(QPalette::Text, t.ink);
    palette.setColor(QPalette::PlaceholderText, t.dim);
    palette.setColor(QPalette::Button, t.raise);
    palette.setColor(QPalette::ButtonText, t.ink);
    palette.setColor(QPalette::BrightText, t.s5);
    palette.setColor(QPalette::Highlight, t.sel);
    palette.setColor(QPalette::HighlightedText, t.ink);
    palette.setColor(QPalette::Accent, t.accent);
    palette.setColor(QPalette::Link, t.accent);
    palette.setColor(QPalette::ToolTipBase, t.raise);
    palette.setColor(QPalette::ToolTipText, t.ink);
    palette.setColor(QPalette::Light, t.raise);
    palette.setColor(QPalette::Midlight, t.raise);
    palette.setColor(QPalette::Mid, t.line);
    palette.setColor(QPalette::Dark, t.line);
    palette.setColor(QPalette::Shadow, t.bg);
    for (const auto role : {QPalette::WindowText, QPalette::Text, QPalette::ButtonText}) {
        QColor faint = t.dim;
        faint.setAlphaF(0.55f);
        palette.setColor(QPalette::Disabled, role, faint);
    }

    if (!qobject_cast<SemiStyle *>(QApplication::style()))
        QApplication::setStyle(new SemiStyle);
    QApplication::setFont(t.ui);
    QApplication::setPalette(palette);
    QToolTip::setPalette(palette);
    QToolTip::setFont(t.ui);
    for (QWidget *widget : app.allWidgets())
        widget->update();
    emit themeNotifier()->changed();
}

static const QString THEME = u"theme"_s;

Theme rememberedTheme()
{
    return QSettings().value(THEME).toString() == u"paper"_s ? Theme::Paper : Theme::Graphite;
}

void rememberTheme(Theme theme)
{
    QSettings().setValue(THEME, theme == Theme::Paper ? u"paper"_s : u"graphite"_s);
}
