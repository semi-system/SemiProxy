#include "HexView.h"
#include "MessageEditor.h"
#include "MessagePane.h"
#include "Tokens.h"

#include <QElapsedTimer>
#include <QInputMethodEvent>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QtTest>

using namespace Qt::StringLiterals;

class tst_editor : public QObject
{
    Q_OBJECT

private slots:
    void initTestCase() { applyTheme(*qApp, Theme::Graphite); }

    void keepsEveryByte_data()
    {
        QTest::addColumn<QByteArray>("bytes");
        QTest::newRow("line ends of every kind") << QByteArray("a\r\nb\nc\rd");
        QTest::newRow("control characters") << QByteArray("\0\x01\xff\xfe", 4);
        QTest::newRow("broken UTF-8") << QByteArray("\xc3\x28");
        QByteArray all;
        for (int i = 0; i < 256; ++i)
            all.append(char(i));
        QTest::newRow("every value") << all;
        QTest::newRow("nothing") << QByteArray();
    }

    void keepsEveryByte()
    {
        QFETCH(QByteArray, bytes);
        MessageEditor editor;
        editor.setBytes("what was there before");
        editor.setBytes(bytes);
        QCOMPARE(editor.bytes(), bytes);
    }

    void typingVietnamese()
    {
        MessageEditor editor;
        commit(editor, u"tiếng Việt"_s);
        QCOMPARE(editor.bytes(), QByteArray("tiếng Việt"));
    }

    void enterMakesTheLineEndOfHttp()
    {
        MessageEditor editor;
        QTest::keyClick(&editor, Qt::Key_Return);
        QCOMPARE(editor.bytes(), QByteArray("\r\n"));
    }

    void readOnlyRefusesInput()
    {
        MessageEditor editor;
        editor.setBytes("same");
        editor.setReadOnly(true);
        commit(editor, u"x"_s);
        QTest::keyClick(&editor, Qt::Key_Delete);
        QCOMPARE(editor.bytes(), QByteArray("same"));
        editor.setBytes("new");
        QCOMPARE(editor.bytes(), QByteArray("new"));
    }

    void findsAndStartsOver()
    {
        MessageEditor editor;
        editor.setBytes("Token one token two");
        QVERIFY(editor.find("token", true));
        QCOMPARE(editor.selectionStart(), 0);
        QVERIFY(editor.find("token", true));
        QCOMPARE(editor.selectionStart(), 10);
        QVERIFY(editor.find("token", true));
        QCOMPARE(editor.selectionStart(), 0);
        QVERIFY(editor.find("token", false));
        QCOMPARE(editor.selectionStart(), 10);
        QVERIFY(!editor.find("nowhere", true));
    }

    void partsHaveTheirColours()
    {
        MessageEditor editor;
        const QByteArray text("POST / HTTP/1.1\r\nHost: x\r\n\r\n{\"a\": 12, \"b\": \"c\"}");
        editor.resize(600, 300);
        editor.setBytes(text);
        editor.show();
        editor.grab();
        QCOMPARE(editor.partAt(0), MessageEditor::Start);
        QCOMPARE(editor.partAt(text.indexOf("Host")), MessageEditor::Name);
        QCOMPARE(editor.partAt(text.indexOf("x\r")), MessageEditor::Plain);
        QCOMPARE(editor.partAt(text.indexOf("\"a\"")), MessageEditor::Name);
        QCOMPARE(editor.partAt(text.indexOf("12")), MessageEditor::Number);
        QCOMPARE(editor.partAt(text.indexOf("\"c\"")), MessageEditor::String);
    }

    void tenMegabytesOpenFast_data()
    {
        QTest::addColumn<QByteArray>("bytes");
        const QByteArray item(R"({"id":123,"name":"Blue mug","tags":["a","b"]},)");
        QTest::newRow("one line") << "HTTP/1.1 200 OK\r\n\r\n[" + item.repeated(10'000'000 / int(item.size())) + "0]";
        QTest::newRow("many lines") << "HTTP/1.1 200 OK\r\n\r\n[" + (item + "\n").repeated(10'000'000 / int(item.size() + 1)) + "0]";
    }

    void tenMegabytesOpenFast()
    {
        QFETCH(QByteArray, bytes);
        MessageEditor editor;
        editor.resize(800, 600);
        editor.show();
        QElapsedTimer timer;
        timer.start();
        editor.setBytes(bytes);
        editor.grab();
        QVERIFY2(timer.elapsed() < 1000, qPrintable(u"%1 ms"_s.arg(timer.elapsed())));
        QCOMPARE(editor.bytes(), bytes);
    }

    // A response that is still arriving is shown again and again, while somebody reads it.
    void moreOfTheSameKeepsThePlace_data()
    {
        QTest::addColumn<QByteArray>("before");
        QTest::addColumn<QByteArray>("after");
        const QByteArray lines = QByteArray("some line\n").repeated(200);
        QTest::newRow("the same") << lines << lines;
        QTest::newRow("longer") << lines << lines + lines;
        QTest::newRow("another end") << lines + "}" << lines + lines + "}";
    }

    void moreOfTheSameKeepsThePlace()
    {
        QFETCH(QByteArray, before);
        QFETCH(QByteArray, after);
        MessagePane pane(u"Response"_s);
        pane.resize(500, 300);
        pane.show();
        pane.setMessage({"HTTP/1.1 200 OK\r\n\r\n", before, before, {}});
        MessageEditor *editor = pane.editor();
        editor->send(SCI_SETFIRSTVISIBLELINE, 50);
        editor->send(SCI_SETSEL, 600, 610);
        editor->send(SCI_SETFIRSTVISIBLELINE, 50);
        pane.setMessage({"HTTP/1.1 200 OK\r\n\r\n", after, after, {}}, MessagePane::SameMessage);
        QCOMPARE(editor->bytes(), "HTTP/1.1 200 OK\r\n\r\n" + after);
        QCOMPARE(editor->send(SCI_GETFIRSTVISIBLELINE), 50);
        QCOMPARE(editor->selectionStart(), 600);
        // Another message is read from its start.
        pane.setMessage({"HTTP/1.1 200 OK\r\n\r\n", after, after, {}});
        QCOMPARE(editor->send(SCI_GETFIRSTVISIBLELINE), 0);
    }

    // Text from a server could otherwise be a page that loads files.
    void notesAreNoPages()
    {
        MessagePane pane(u"Response"_s);
        for (const QLabel *label : pane.findChildren<QLabel *>())
            QCOMPARE(label->textFormat(), Qt::PlainText);
    }

    void hexShowsOffsetsAndText()
    {
        QCOMPARE(HexView::lineOf(QByteArray("GET / HTTP/1.1\r\nHost"), 0), u"00000000  47 45 54 20 2f 20 48 54  54 50 2f 31 2e 31 0d 0a  GET / HTTP/1.1.."_s);
        QCOMPARE(HexView::lineOf(QByteArray("GET / HTTP/1.1\r\nHost"), 1), u"00000010  48 6f 73 74                                       Host"_s);
    }

    void paneShowsWhyItIsCut()
    {
        MessagePane pane(u"Response"_s);
        pane.setMessage({"HTTP/1.1 200 OK\r\n\r\n", "abc", "abc", u"Body cut at 100 MB"_s});
        QVERIFY(pane.noteText().contains(u"cut"_s));
        pane.clear();
        QVERIFY(pane.noteText().isEmpty());
    }

    void paneSwitchesBetweenItsViews()
    {
        MessagePane pane(u"Response"_s);
        pane.setMessage({"HTTP/1.1 200 OK\r\n\r\n", "{\"a\":1}", "{\n  \"a\": 1\n}", {}});
        QCOMPARE(pane.editor()->bytes(), QByteArray("HTTP/1.1 200 OK\r\n\r\n{\n  \"a\": 1\n}"));
        pane.setView(MessagePane::Raw);
        QCOMPARE(pane.editor()->bytes(), QByteArray("HTTP/1.1 200 OK\r\n\r\n{\"a\":1}"));
        pane.setView(MessagePane::Hex);
        QVERIFY(!pane.editor()->isVisibleTo(&pane));
    }

private:
    static void commit(MessageEditor &editor, const QString &text)
    {
        QInputMethodEvent event;
        event.setCommitString(text);
        QApplication::sendEvent(&editor, &event);
    }
};

QTEST_MAIN(tst_editor)
#include "tst_editor.moc"
