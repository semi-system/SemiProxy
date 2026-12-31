#pragma once

#include "Types.h"

#include <QWidget>

class CoreClient;
class MessageEditor;
class QCheckBox;
class QLabel;
class QPushButton;

// Two texts next to each other, with everything marked that is different.
class CompareWindow : public QWidget
{
    Q_OBJECT

public:
    struct Side
    {
        QString name;
        QByteArray bytes;
    };

    CompareWindow(CoreClient *core, const Side &left, const Side &right, bool words, QWidget *parent);

    QString statusText() const;
    MessageEditor *left() const { return m_left; }
    MessageEditor *right() const { return m_right; }
    void go(bool forward); // to the next difference

private:
    void showSpans(const QList<CompareSpan> &spans);
    // The same place on the other side.
    qsizetype across(qsizetype position, bool fromLeft) const;
    void follow(MessageEditor *moved, MessageEditor *other);

    MessageEditor *m_left, *m_right;
    QList<CompareSpan> m_spans;
    QList<int> m_different; // where in m_spans
    int m_current = -1;
    QLabel *m_status;
    QPushButton *m_previous, *m_next;
    QCheckBox *m_together;
    quint64 m_request = 0;
    bool m_following = false;
};
