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

    void setBytes(const QByteArray &bytes);
    QByteArray bytes() const;
    void setReadOnly(bool readOnly);

    // Marks the next or the previous place, from the other end if there is none on this side. Upper and lower case are the same.
    bool find(const QByteArray &text, bool forward);
    qsizetype selectionStart() const;
    Part partAt(qsizetype position) const;

private:
    void applyColors();
    void fitMargin();
    void colorize(qsizetype end);
    qsizetype bodyStart();
    QByteArrayView view(qsizetype from, qsizetype length) const;

    qsizetype m_bodyStart = -1; // unknown until somebody asks
};
