#pragma once

#include <ScintillaEditBase.h>

#include <QByteArray>
#include <QColor>
#include <QList>

// Shows and edits a message as the bytes it is. What is not text is shown by its number, and nothing is ever changed on the way
// in or out.
class MessageEditor : public ScintillaEditBase
{
    Q_OBJECT

public:
    enum Part { Plain, Start, Name, String, Number };

    explicit MessageEditor(QWidget *parent = nullptr);

    // With `keepPlace` it is the same message, maybe with more of it, and what is read or chosen stays where it is.
    void setBytes(const QByteArray &bytes, bool keepPlace = false);
    QByteArray bytes() const;
    void setReadOnly(bool readOnly);

    // A body without a head.
    void setBodyOnly();
    // No message, only some text.
    void setPlain();

    // Shows where payloads go: everything from one of these signs to the next.
    void setPositionSign(const QByteArray &sign);

    enum MarkKind { Changed, Removed, Added, Position };
    struct Mark
    {
        qsizetype from, to;
        MarkKind kind;
    };
    // Colours behind the text, in the place of those that were there before.
    void setMarks(const QList<Mark> &marks);
    static QColor markColor(MarkKind kind);
    void choose(qsizetype from, qsizetype to); // and shows it
    qsizetype top() const; // the first position that can be seen
    void setTop(qsizetype position);

    // Marks the next or the previous place, from the other end if there is none on this side. Upper and lower case are the same.
    bool find(const QByteArray &text, bool forward);
    qsizetype selectionStart() const;
    QByteArray selection() const;
    void replaceSelection(const QByteArray &bytes); // and it stays chosen
    void undo();
    Part partAt(qsizetype position) const;

protected:
    // For editors that have no menu of their own.
    void contextMenuEvent(QContextMenuEvent *event) override;

signals:
    void edited(); // by the user, and not by setBytes

private:
    void applyColors();
    void colorStart();
    void fitMargin();
    void markPositions();
    void colorize(qsizetype end);
    qsizetype bodyStart();
    QByteArrayView view(qsizetype from, qsizetype length) const;

    qsizetype m_bodyStart = -1; // unknown until somebody asks
    bool m_loading = false;
    bool m_plain = false;
    char m_class = 0; // the first digit of the status
    bool m_bodyOnly = false;
    QByteArray m_sign;
    bool m_marking = false;
};
