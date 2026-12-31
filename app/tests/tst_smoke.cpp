#include "semi_bridge_cxx/lib.h"

#include <QtTest>

class tst_smoke : public QObject
{
    Q_OBJECT

private slots:
    void versionComesFromRust()
    {
        QCOMPARE(QString::fromStdString(std::string(semi::core_version())), QStringLiteral(APP_VERSION));
    }
};

QTEST_GUILESS_MAIN(tst_smoke)
#include "tst_smoke.moc"
