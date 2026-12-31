#include "CoreClient.h"
#include "HistoryModel.h"
#include "HistoryPage.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "Tokens.h"

#include <QElapsedTimer>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QScrollBar>
#include <QSettings>
#include <QSplitter>
#include <QTableView>
#include <QTemporaryDir>
#include <QtTest>

using namespace Qt::StringLiterals;

class tst_history : public QObject
{
    Q_OBJECT

private slots:
    void initTestCase()
    {
        applyTheme(*qApp, Theme::Graphite);
        QSettings::setDefaultFormat(QSettings::IniFormat);
        QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, m_settings.path());
    }

    void init()
    {
        QSettings().clear();
        m_folder = std::make_unique<QTemporaryDir>();
        QString error;
        m_core = CoreClient::open(m_folder->path(), &error);
        QVERIFY2(m_core, qPrintable(error));
        openPage();
    }

    void cleanup()
    {
        m_page.reset();
        m_core.reset();
    }

    void columnsFollowTheSpec()
    {
        QStringList names;
        for (int i = 0; i < model()->columnCount(); ++i)
            names << model()->headerData(i, Qt::Horizontal).toString();
        QCOMPARE(names, QStringList({u"#"_s, u"Host"_s, u"Method"_s, u"URL"_s, u"Params"_s, u"Edited"_s, u"Status"_s, u"Length"_s, u"MIME"_s,
                                     u"Title"_s, u"Notes"_s, u"TLS"_s, u"IP"_s, u"Time"_s}));
    }

    // The arrow of the sorted column needs some of the room.
    void headersFit()
    {
        const QHeaderView *header = table()->horizontalHeader();
        for (int i = 0; i < model()->columnCount(); ++i) {
            const int text = header->fontMetrics().horizontalAdvance(model()->headerData(i, Qt::Horizontal).toString());
            QVERIFY2(header->sectionSize(i) >= text + 2 * 9 + 14, qPrintable(model()->headerData(i, Qt::Horizontal).toString()));
        }
    }

    void cellsShowTheRow()
    {
        fill(20);
        const auto cell = [&](int row, int column) { return model()->index(row, column).data().toString(); };
        QCOMPARE(cell(12, HistoryModel::Number), u"13"_s);
        QCOMPARE(cell(12, HistoryModel::Host), u"https://shop.example.test"_s);
        QCOMPARE(cell(12, HistoryModel::Method), u"POST"_s);
        QCOMPARE(cell(12, HistoryModel::Url), u"/api/v1/checkout"_s);
        QCOMPARE(cell(12, HistoryModel::Params), u"✓"_s);
        QCOMPARE(cell(0, HistoryModel::Params), QString());
        QCOMPARE(cell(12, HistoryModel::Status), u"500"_s);
        QCOMPARE(cell(12, HistoryModel::Time), u"912 ms"_s);
        QCOMPARE(model()->index(12, HistoryModel::Status).data(Qt::ForegroundRole).value<QColor>(), tokens().s5);
    }

    // A server chooses the title of its page, and this is not a place for pages.
    void tooltipsAreNoPages()
    {
        const QString hostile = u"<img src=\"file://evil.example/x.png\">"_s;
        const QString shown = HistoryModel::plainToolTip(hostile);
        QVERIFY(!shown.contains(u"<img"_s) && shown.contains(u"&lt;img"_s));
        QVERIFY(HistoryModel::plainToolTip({}).isEmpty());
    }

    void certificatesThatAreNotTrustedAreMarked()
    {
        fill(20);
        const QModelIndex bad = model()->index(15, HistoryModel::Tls), good = model()->index(0, HistoryModel::Tls);
        QCOMPARE(bad.data(Qt::ForegroundRole).value<QColor>(), tokens().s4);
        QVERIFY(bad.data(Qt::ToolTipRole).toString().contains(u"expired"_s));
        QVERIFY(good.data(Qt::ForegroundRole).value<QColor>() != tokens().s4);
    }

    // Nothing of the message has changed then, and somebody may be reading it.
    void notesDoNotLoadTheMessagesAgain()
    {
        fill(20);
        table()->selectRow(3);
        QTRY_VERIFY(shown(u"responsePane"_s).startsWith("HTTP/1.1 200"));
        QSignalSpy loads(m_core.get(), &CoreClient::messageReady);
        m_core->annotate(m_page->currentId(), u"note"_s, 1);
        QTRY_COMPARE(model()->index(3, HistoryModel::Notes).data().toString(), u"note"_s);
        QTest::qWait(500);
        QCOMPARE(loads.count(), 0);
    }

    void thePageIsEmptyAtFirst()
    {
        QVERIFY(m_page->emptyText().contains(u"Open the browser"_s));
        QSignalSpy spy(m_page.get(), &HistoryPage::browserWanted);
        QTest::mouseClick(m_page->findChild<QPushButton *>(u"emptyAction"_s), Qt::LeftButton);
        QCOMPARE(spy.count(), 1);
        fill(1);
        QVERIFY(m_page->emptyText().isEmpty());
    }

    void selectionShowsBothMessages()
    {
        fill(20);
        table()->selectRow(12);
        QTRY_VERIFY(shown(u"requestPane"_s).startsWith("POST /api/v1/checkout"));
        QTRY_VERIFY(shown(u"responsePane"_s).startsWith("HTTP/1.1 500"));
        QVERIFY(shown(u"responsePane"_s).contains("\n  \"error\": \"not_possible\""));
    }

    void selectionSurvivesNewRows()
    {
        fill(100);
        table()->selectRow(5);
        table()->verticalScrollBar()->setValue(3);
        const quint64 id = m_page->currentId();
        fill(100);
        QCOMPARE(table()->currentIndex().row(), 5);
        QCOMPARE(m_page->currentId(), id);
        QCOMPARE(table()->verticalScrollBar()->value(), 3);

        // Newest first: the row moves down, and what can be seen stays the same.
        table()->sortByColumn(HistoryModel::Number, Qt::DescendingOrder);
        QTRY_COMPARE(table()->currentIndex().row(), 194);
        table()->verticalScrollBar()->setValue(100);
        fill(10);
        QTRY_COMPARE(table()->currentIndex().row(), 204);
        QCOMPARE(m_page->currentId(), id);
        QCOMPARE(table()->verticalScrollBar()->value(), 110);
    }

    void lateMessagesAreIgnored()
    {
        fill(20);
        table()->selectRow(3);
        table()->selectRow(12);
        QTRY_VERIFY(shown(u"requestPane"_s).startsWith("POST /api/v1/checkout"));
        QTest::qWait(100);
        QVERIFY(shown(u"requestPane"_s).startsWith("POST /api/v1/checkout"));
    }

    void wordsNarrowTheTable()
    {
        fill(20);
        filterField()->setText(u"orders"_s);
        QTRY_COMPARE(model()->rowCount(), 1);
        QCOMPARE(m_page->countText(), u"1 of 20"_s);
        filterField()->setText(u"nowhere"_s);
        QTRY_COMPARE(model()->rowCount(), 0);
        QVERIFY(m_page->emptyText().contains(u"filter"_s));
        QTest::mouseClick(m_page->findChild<QPushButton *>(u"emptyAction"_s), Qt::LeftButton);
        QTRY_COMPARE(model()->rowCount(), 20);
        QVERIFY(filterField()->text().isEmpty());
    }

    void badRegexIsShownInTheBar()
    {
        fill(20);
        m_page->findChild<QPushButton *>(u"regex"_s)->click();
        filterField()->setText(u"orders("_s);
        QTRY_VERIFY(m_page->problemText().contains(u"character 7"_s));
        QCOMPARE(model()->rowCount(), 20);
        filterField()->setText(u"orders/[0-9]+"_s);
        QTRY_COMPARE(model()->rowCount(), 1);
        QVERIFY(m_page->problemText().isEmpty());
    }

    void notesAndColoursAreShown()
    {
        fill(3);
        table()->selectRow(1);
        m_core->annotate(m_page->currentId(), u"look here"_s, 2);
        QTRY_COMPARE(model()->index(1, HistoryModel::Notes).data().toString(), u"look here"_s);
        QVERIFY(model()->index(1, 0).data(Qt::BackgroundRole).isValid());
        QVERIFY(!model()->index(0, 0).data(Qt::BackgroundRole).isValid());
    }

    void layoutIsRemembered()
    {
        fill(3);
        m_page->setMessageLayout(HistoryPage::Stacked);
        auto *messages = m_page->findChild<QSplitter *>(u"messages"_s);
        messages->setSizes({100, 300});
        const QList<int> sizes = messages->sizes();
        table()->setColumnWidth(HistoryModel::Url, 333);
        m_page.reset();
        openPage();
        messages = m_page->findChild<QSplitter *>(u"messages"_s);
        QCOMPARE(m_page->messageLayout(), HistoryPage::Stacked);
        QCOMPARE(messages->orientation(), Qt::Vertical);
        QCOMPARE(messages->sizes(), sizes);
        QCOMPARE(table()->columnWidth(HistoryModel::Url), 333);
        m_page->setMessageLayout(HistoryPage::Tabs);
        m_page.reset();
        openPage();
        QCOMPARE(m_page->messageLayout(), HistoryPage::Tabs);
    }

    void scrollingHundredThousandRows()
    {
#ifdef NDEBUG
        const int rows = 100'000, allowed = 50;
#else
        const int rows = 10'000, allowed = 250; // Without optimization, and maybe with a sanitizer, it only has to work.
#endif
        fill(rows);
        QList<qint64> times;
        QScrollBar *bar = table()->verticalScrollBar();
        for (int step = 0; step < 200; ++step) {
            QElapsedTimer timer;
            timer.start();
            bar->setValue(int(qint64(bar->maximum()) * step / 199));
            table()->viewport()->grab();
            times << timer.nsecsElapsed() / 1'000'000;
        }
        std::sort(times.begin(), times.end());
        QVERIFY2(times[190] < allowed, qPrintable(u"%1 ms"_s.arg(times[190])));
    }

private:
    void openPage()
    {
        m_page = std::make_unique<HistoryPage>(m_core.get());
        m_page->resize(1400, 800);
        m_page->show();
        QVERIFY(QTest::qWaitForWindowExposed(m_page.get()));
    }

    void fill(int rows)
    {
        const qint64 before = m_core->total();
        m_core->addSamples(rows);
        QTRY_COMPARE_WITH_TIMEOUT(m_core->count(), before + rows, 60'000);
        QTRY_COMPARE(model()->rowCount(), int(before + rows));
    }

    QTableView *table() const { return m_page->findChild<QTableView *>(); }
    QAbstractItemModel *model() const { return table()->model(); }
    QLineEdit *filterField() const { return m_page->findChild<QLineEdit *>(u"filter"_s); }
    QByteArray shown(const QString &pane) const { return m_page->findChild<MessagePane *>(pane)->editor()->bytes(); }

    QTemporaryDir m_settings;
    std::unique_ptr<QTemporaryDir> m_folder;
    std::unique_ptr<CoreClient> m_core;
    std::unique_ptr<HistoryPage> m_page;
};

QTEST_MAIN(tst_history)
#include "tst_history.moc"
