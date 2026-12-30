#pragma once

#include <ScintillaEditBase.h>

#include <QByteArray>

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

    // Marks the next or the previous place, from the other end if there is none on this side. Upper and lower case are the same.
    bool find(const QByteArray &text, bool forward);
    qsizetype selectionStart() const;
    QByteArray selection() const;
    void replaceSelection(const QByteArray &bytes); // and it stays chosen
    void undo();
    Part partAt(qsizetype position) const;

signals:
    void edited(); // by the user, and not by setBytes

private:
    void applyColors();
    void fitMargin();
    void colorize(qsizetype end);
    qsizetype bodyStart();
    QByteArrayView view(qsizetype from, qsizetype length) const;

    qsizetype m_bodyStart = -1; // unknown until somebody asks
    bool m_loading = false;
};
