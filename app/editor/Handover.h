#pragma once

#include <QByteArray>
#include <QObject>

// What a message or a part of it is sent to, wherever it is shown.
class Handover : public QObject
{
    Q_OBJECT

signals:
    void toDecoder(const QByteArray &bytes);
    void toComparer(const QByteArray &bytes);
};

Handover *handover();
