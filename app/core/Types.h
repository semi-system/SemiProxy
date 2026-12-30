#pragma once

#include <QByteArray>
#include <QJsonObject>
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
    bool versions = false; // whether there is one as it came and one as it was passed on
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

struct InterceptRules
{
    bool enabled = false;
    bool responses = false;
    bool inScopeOnly = false;
    bool skipStatic = true; // pictures, fonts, styles and scripts
};

// A message that waits in Intercept.
struct HeldMessage
{
    quint64 id = 0;
    quint64 exchange = 0; // its row
    bool response = false;
    QString method, url;
    int status = 0;
    quint64 length = 0;
    qint64 sinceMs = 0;
};

struct ScopeRule
{
    bool enabled = true;
    bool include = true;
    QString text;
    bool regex = false;

    bool operator==(const ScopeRule &) const = default;
};

// What Match and replace changes. The names are those of the core.
struct ReplaceRule
{
    enum Part { FirstLine, Header, Body };

    bool enabled = true;
    bool response = false;
    Part part = Header;
    QString find, with;
    bool regex = false;
    QString comment;

    bool operator==(const ReplaceRule &) const = default;
};

// Another proxy on the way to the servers.
struct UpstreamProxy
{
    bool on = false; // or only remembered
    bool socks = false; // SOCKS5, and otherwise HTTP
    QString host;
    quint16 port = 8080;
    QString user, password;
    QStringList except; // hosts that are reached without it

    bool operator==(const UpstreamProxy &) const = default;
};

// Whether an AI on this computer may use SemiProxy, and what it may do.
struct AiAccess
{
    bool on = false;
    quint16 port = 8765;
    QString token; // without it nobody gets in
    bool send = false; // requests to what is in scope, and not only read
    bool hideSecrets = true;

    QString url() const { return QStringLiteral("http://127.0.0.1:%1/mcp").arg(port); }
    bool operator==(const AiAccess &) const = default;
};

// Where a request goes, whatever it says itself.
struct Target
{
    QString host;
    quint16 port = 443;
    bool tls = true;
    bool otherSni = false; // the TLS handshake names `sni` and not the host, or nothing if that is empty
    QString sni;

    QString url() const
    {
        const QString shown = host.contains(QLatin1Char(':')) ? QStringLiteral("[%1]").arg(host) : host;
        const bool usual = port == (tls ? 443 : 80);
        return (tls ? QStringLiteral("https://") : QStringLiteral("http://")) + shown + (usual ? QString() : QStringLiteral(":%1").arg(port));
    }
    bool operator==(const Target &) const = default;
};

struct RepeaterRequest
{
    quint64 id = 0; // of its tab
    QString name;
    Target target;
    QByteArray request;
};

struct RepeaterEntry
{
    quint64 id = 0; // 0 if there is none
    Target target;
    int status = 0; // 0 without an answer
    quint64 length = 0;
    QString tlsVersion, ip;
    int totalMs = 0;
    int redirects = 0;
    QString problem;
    qint64 sentMs = 0;
};

// The same order as in the core.
enum class Redirects { Never, SameHost, InScope, Always };

struct SendOptions
{
    bool updateLength = true;
    bool closeConnection = false;
    Redirects redirects = Redirects::Never;
};

// An attack that is being prepared. The configuration is JSON, as the core reads and writes it.
struct IntruderRequest
{
    quint64 id = 0; // of its tab
    QString name;
    QJsonObject config;
};

struct AttackInfo
{
    enum Phase { Running, Paused, Done, Stopped };

    quint64 id = 0; // 0 if there is none
    QString name;
    Phase phase = Stopped;
    qint64 total = -1; // -1 if it cannot be counted
    quint64 sent = 0, failed = 0;
    qint64 startedMs = 0;
    QString problem;
    QJsonObject config;
};

struct AttackResult
{
    quint64 number = 0;
    int position = -1; // -1 if it is not a sniper
    QStringList payloads;
    int status = 0; // 0 without an answer
    quint64 length = 0;
    int durationMs = 0;
    qint64 firstByteMs = -1;
    QString error;
    QList<bool> matches;
    QStringList extracts;
};

// The same order as in the core.
enum class ResultOrder { Number, Payload, Position, Status, Length, Duration, FirstByte, Error, Matches, Extracts };

// The same order as in the core.
enum class Codec { Url, UrlAll, Html, Base64, Hex, Gzip };

// Each table has a filter and an order of its own. The same order as in the core.
enum class RowTable { History, SiteMap };

// A host or a folder of the site map.
struct SiteItem
{
    QString name, url;
    bool hasChildren = false;
    bool requested = false; // itself, and not only something below it
};

// A message of a WebSocket.
struct WsRow
{
    // The same order as in the core.
    enum Kind { Text, Binary, Close, Ping, Pong };

    quint64 id = 0;
    quint64 exchange = 0; // the row with which its connection began
    QString url;
    bool outgoing = false; // from the client to the server
    Kind kind = Text;
    quint64 length = 0;
    qint64 timeMs = 0;
};

// The same place in two texts, which begins where the one before ends.
struct CompareSpan
{
    // The same order as in the core.
    enum Kind { Same, Changed, Removed, Added };

    Kind kind = Same;
    qint64 leftEnd = 0, rightEnd = 0;
};

struct HistoryFilter
{
    QString text;
    bool regex = false;
    bool bodies = false;
    quint8 statuses = 0; // bits of the classes, or 0 for all
    quint8 mimes = 0;    // bits of the kinds, or 0 for all
    bool inScope = false;
    SortBy sortBy = SortBy::Id;
    bool descending = false;
    QString under; // only this address and what is below it

    bool operator==(const HistoryFilter &) const = default;
};
