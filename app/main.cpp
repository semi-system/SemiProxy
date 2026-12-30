#include "CoreClient.h"
#include "MainWindow.h"
#include "Tokens.h"

#include <QApplication>
#include <QCommandLineParser>
#include <QDir>
#include <QFileInfo>
#include <QIcon>
#include <QMessageBox>
#include <QSettings>
#include <QStandardPaths>
#include <QTableView>
#include <QTimer>

using namespace Qt::StringLiterals;

// Has to be known before Qt looks at the screens, which is before it can read arguments itself.
static void applyScale(int argc, char *argv[])
{
    for (int i = 1; i + 1 < argc; ++i) {
        if (qstrcmp(argv[i], "--scale") == 0)
            qputenv("QT_SCALE_FACTOR", argv[i + 1]);
    }
}

int main(int argc, char *argv[])
{
    applyScale(argc, argv);
    QApplication app(argc, argv);
    QApplication::setApplicationName(u"SemiProxy"_s);
    QApplication::setOrganizationName(u"semi-system"_s);
    QApplication::setApplicationVersion(QStringLiteral(APP_VERSION));
    QApplication::setWindowIcon(QIcon(u":/icon/semiproxy.png"_s));
    QGuiApplication::setDesktopFileName(u"semiproxy"_s);

    QCommandLineParser parser;
    parser.addHelpOption();
    parser.addVersionOption();
    parser.addOptions({
        {u"data"_s, u"Keep everything in <folder> instead of the usual place."_s, u"folder"_s},
        {u"screenshot"_s, u"Save a picture of the window to <file>, then exit."_s, u"file"_s},
        {u"scale"_s, u"Draw everything <factor> times as large."_s, u"factor"_s},
        {u"theme"_s, u"Start with graphite or paper."_s, u"name"_s},
        {u"demo"_s, u"Begin with so many made-up <rows>."_s, u"rows"_s},
    });
    parser.addPositionalArgument(u"project"_s, u"A project to open."_s, u"[project]"_s);
    parser.process(app);

    if (parser.isSet(u"data"_s)) {
        QSettings::setDefaultFormat(QSettings::IniFormat);
        QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, parser.value(u"data"_s));
    }
    Theme theme = rememberedTheme();
    if (parser.isSet(u"theme"_s))
        theme = parser.value(u"theme"_s) == u"paper"_s ? Theme::Paper : Theme::Graphite;
    applyTheme(app, theme);

    const QString folder = parser.isSet(u"data"_s) ? parser.value(u"data"_s) : QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
    QDir().mkpath(folder);
    QString error;
    const std::unique_ptr<CoreClient> core = CoreClient::open(folder, &error);
    if (!core) {
        QMessageBox::critical(nullptr, u"SemiProxy"_s, QObject::tr("SemiProxy cannot start.\n\n%1").arg(error));
        return 1;
    }

    MainWindow window(core.get());
    window.start();
    window.show();
    if (const QStringList projects = parser.positionalArguments(); !projects.isEmpty())
        window.openPath(QFileInfo(projects.first()).absoluteFilePath());
    if (parser.isSet(u"demo"_s)) {
        core->addSamples(parser.value(u"demo"_s).toInt());
        QTimer::singleShot(200, &window, [&] { window.findChild<QTableView *>()->selectRow(12); });
    }

    if (parser.isSet(u"screenshot"_s)) {
        QTimer::singleShot(800, &window, [&] {
            QApplication::exit(window.grab().save(parser.value(u"screenshot"_s)) ? 0 : 1);
        });
    }
    return QApplication::exec();
}
