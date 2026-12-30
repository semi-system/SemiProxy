#pragma once

#include <QByteArray>
#include <QList>
#include <QString>

// What the core tells, in the types of Qt.

struct HistoryRow
{
    enum State { Running, Done, Aborted, Failed };

    quint64 id = 0;
    QString host, method, target, url;
    bool params = false; // whether it has a query or a body
    bool edited = false;
    int status = 0; // 0 without a response
    quint64 length = 0;
    QString mime, title, notes;
    int color = 0; // 0 is none
    QString tlsVersion, ip;
    qint64 startedMs = 0;
    qint64 durationMs = -1; // -1 while it is running
    State state = Running;
    QString error;
    QString verifyError; // why the certificate of the server is not trusted, or empty
};

struct MessageView
{
    QByteArray head;
    QByteArray body;   // as it was sent
    QByteArray pretty; // the body as people like to read it
    QString note;      // why something is missing, or empty
};

struct Listener
{
    QString address;
    quint16 port = 0;
    QString error; // empty if it listens
};

struct Browser
{
    QString name, path;
};

// The same order as in the core.
enum class SortBy { Id, Host, Method, Url, Params, Edited, Status, Length, Mime, Title, Notes, Tls, Ip, Time };

struct HistoryFilter
{
    QString text;
    bool regex = false;
    bool bodies = false;
    quint8 statuses = 0; // bits of the classes, or 0 for all
    quint8 mimes = 0;    // bits of the kinds, or 0 for all
    SortBy sortBy = SortBy::Id;
    bool descending = false;

    bool operator==(const HistoryFilter &) const = default;
};
