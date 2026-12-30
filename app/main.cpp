#include <QApplication>
#include <QCommandLineParser>
#include <QMainWindow>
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

    QCommandLineParser parser;
    parser.addHelpOption();
    parser.addVersionOption();
    parser.addOptions({
        {u"data"_s, u"Keep everything in <folder> instead of the usual place."_s, u"folder"_s},
        {u"screenshot"_s, u"Save a picture of the window to <file>, then exit."_s, u"file"_s},
        {u"scale"_s, u"Draw everything <factor> times as large."_s, u"factor"_s},
    });
    parser.process(app);

    QMainWindow window;
    window.setWindowTitle(u"SemiProxy"_s);
    window.resize(1440, 860);
    window.show();

    if (parser.isSet(u"screenshot"_s)) {
        QTimer::singleShot(500, &window, [&] {
            QApplication::exit(window.grab().save(parser.value(u"screenshot"_s)) ? 0 : 1);
        });
    }
    return QApplication::exec();
}
