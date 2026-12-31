#include "CoreClient.h"
#include "MainWindow.h"
#include "Tokens.h"

#include <QSettings>
#include <QTemporaryDir>
#include <QtTest>

using namespace Qt::StringLiterals;

class tst_theme : public QObject
{
    Q_OBJECT

private slots:
    void initTestCase()
    {
        QVERIFY(m_folder.isValid());
        QSettings::setDefaultFormat(QSettings::IniFormat);
        QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, m_folder.path());
    }

    void graphiteMatchesTheMockup()
    {
        applyTheme(*qApp, Theme::Graphite);
        QCOMPARE(tokens().bg, QColor(u"#1b1d21"_s));
        QCOMPARE(tokens().accent, QColor(u"#9aa8ff"_s));
    }

    void paperMatchesTheMockup()
    {
        applyTheme(*qApp, Theme::Paper);
        QCOMPARE(tokens().panel, QColor(u"#fbfcfd"_s));
        QCOMPARE(qApp->palette().color(QPalette::Base), tokens().panel);
    }

    void textIsReadable_data()
    {
        QTest::addColumn<QColor>("fore");
        QTest::addColumn<QColor>("back");
        for (const Theme theme : {Theme::Graphite, Theme::Paper}) {
            applyTheme(*qApp, theme);
            const Tokens t = tokens();
            const QList<std::pair<const char *, QColor>> fores{{"ink", t.ink}, {"dim", t.dim}, {"s2", t.s2}, {"s3", t.s3}, {"s4", t.s4}, {"s5", t.s5}};
            const QList<std::pair<const char *, QColor>> backs{{"bg", t.bg}, {"panel", t.panel}, {"sel", t.sel}};
            const char *name = theme == Theme::Graphite ? "graphite" : "paper";
            for (const auto &[f, fore] : fores)
                for (const auto &[b, back] : backs)
                    QTest::addRow("%s %s on %s", name, f, b) << fore << back;
            QTest::addRow("%s button", name) << t.onAccent << t.accent;
        }
    }

    void textIsReadable()
    {
        QFETCH(QColor, fore);
        QFETCH(QColor, back);
        const double a = luminance(fore), b = luminance(back);
        const double contrast = (std::max(a, b) + 0.05) / (std::min(a, b) + 0.05);
        QVERIFY2(contrast >= 4.5, qPrintable(u"only %1"_s.arg(contrast)));
    }

    void theNotifierTellsOfAChange()
    {
        applyTheme(*qApp, Theme::Graphite);
        QSignalSpy spy(themeNotifier(), &ThemeNotifier::changed);
        applyTheme(*qApp, Theme::Paper);
        QCOMPARE(spy.count(), 1);
    }

    void editorsUseTheFontWeBring()
    {
        QCOMPARE(QFontInfo(tokens().mono).family(), u"JetBrains Mono NL"_s);
    }

    void tabsFollowBurpOrder()
    {
        const std::unique_ptr<CoreClient> core = CoreClient::open(m_folder.path(), nullptr);
        MainWindow window(core.get());
        QCOMPARE(window.tabTexts(), QStringList({u"Target"_s, u"Proxy"_s, u"Intruder"_s, u"Repeater"_s, u"Decoder"_s, u"Comparer"_s}));
    }

    void shortcutsSwitchTabs_data()
    {
        QTest::addColumn<int>("key");
        QTest::addColumn<int>("tab");
        QTest::newRow("target") << int(Qt::Key_T) << int(MainWindow::Target);
        QTest::newRow("proxy") << int(Qt::Key_P) << int(MainWindow::Proxy);
        QTest::newRow("intruder") << int(Qt::Key_I) << int(MainWindow::Intruder);
        QTest::newRow("repeater") << int(Qt::Key_R) << int(MainWindow::Repeater);
    }

    void shortcutsSwitchTabs()
    {
        QFETCH(int, key);
        QFETCH(int, tab);
        const std::unique_ptr<CoreClient> core = CoreClient::open(m_folder.path(), nullptr);
        MainWindow window(core.get());
        window.show();
        QVERIFY(QTest::qWaitForWindowActive(&window));
        window.showTab(MainWindow::Comparer);
        QTest::keyClick(&window, Qt::Key(key), Qt::ControlModifier | Qt::ShiftModifier);
        QCOMPARE(int(window.currentTab()), tab);
    }

    void theThemeIsRemembered()
    {
        rememberTheme(Theme::Paper);
        QCOMPARE(rememberedTheme(), Theme::Paper);
        rememberTheme(Theme::Graphite);
        QCOMPARE(rememberedTheme(), Theme::Graphite);
    }

private:
    static double luminance(const QColor &color)
    {
        const auto part = [](double value) { return value <= 0.03928 ? value / 12.92 : std::pow((value + 0.055) / 1.055, 2.4); };
        return 0.2126 * part(color.redF()) + 0.7152 * part(color.greenF()) + 0.0722 * part(color.blueF());
    }

    QTemporaryDir m_folder;
};

QTEST_MAIN(tst_theme)
#include "tst_theme.moc"
