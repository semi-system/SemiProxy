#pragma once

#include <QColor>
#include <QFont>
#include <QObject>

class QApplication;

enum class Theme { Graphite, Paper };

// Every colour, distance and font of the interface. Nothing else names one.
struct Tokens
{
    QColor bg, panel, raise, line, ink, dim, accent, onAccent, sel;
    QColor s2, s3, s4, s5;   // the classes of status codes
    QColor key, str, num;    // parts of a message
    int rowHeight = 24;
    int controlHeight = 28;
    int radius = 5;
    int gap = 8;
    QFont ui, mono;
};

const Tokens &tokens();
// Behind rows that somebody has marked: red, orange, yellow, green, cyan, blue, pink and gray, from 1 on.
QColor highlight(int color);
Theme currentTheme();
void applyTheme(QApplication &app, Theme theme);

Theme rememberedTheme();
void rememberTheme(Theme theme);

// For what keeps colours of its own and has to fetch them again.
class ThemeNotifier : public QObject
{
    Q_OBJECT

signals:
    void changed();
};

ThemeNotifier *themeNotifier();
