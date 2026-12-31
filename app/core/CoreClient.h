#pragma once

#include "Types.h"
#include "UiWaker.h"

#include <QObject>
#include <QSet>

#include <array>
#include <memory>
#include <optional>

// The core for the interface: calls go in, signals come out, always on the thread of this object. What takes time is answered by a
// signal that has the number which the call returned.
class CoreClient : public QObject
{
    Q_OBJECT

public:
    // Null if it cannot start, with the reason.
    static std::unique_ptr<CoreClient> open(const QString &folder, QString *error);
    ~CoreClient() override;

    static QList<Browser> findBrowsers();

    void setView(const HistoryFilter &filter, RowTable table = RowTable::History);
    qint64 count(RowTable table = RowTable::History) const { return m_counts[size_t(table)]; }
    qint64 total() const; // without the filter
    QList<HistoryRow> page(qint64 from, int count, RowTable table = RowTable::History) const;
    qint64 position(quint64 id, RowTable table = RowTable::History) const; // in the current view, or -1
    // `edited` is the message as it was passed on, if it was changed.
    quint64 loadMessage(quint64 id, bool response, bool edited = false);
    void annotate(quint64 id, const QString &notes, int color);
    QString copyAsCurl(quint64 id, bool edited = false) const;

    // Messages of WebSockets.
    void filterFrames(const QString &text, bool inScope);
    QList<WsRow> framePage(qint64 from, int count) const;
    quint64 loadFrame(quint64 id);

    void setIntercept(const InterceptRules &rules);
    const InterceptRules &intercept() const { return m_intercept; }
    const QList<HeldMessage> &held() const { return m_held; } // the oldest first
    QByteArray heldContent(quint64 id) const;
    void forward(quint64 id, const std::optional<QByteArray> &edited = {}, bool holdResponse = false);
    void dropHeld(quint64 id);
    void forwardAll();

    QList<ScopeRule> scope() const;
    void setScope(const QList<ScopeRule> &rules);
    void addToScope(const QString &start, bool include); // or what is excluded from it
    // What is below the place in the site map to which these names lead.
    QList<SiteItem> siteChildren(const QStringList &names, bool inScopeOnly) const;
    static QString scopeProblem(const ScopeRule &rule); // or nothing

    QList<ReplaceRule> replaceRules(bool *inScopeOnly = nullptr) const;
    void setReplaceRules(const QList<ReplaceRule> &rules, bool inScopeOnly);
    static QString replaceProblem(const ReplaceRule &rule); // or nothing

    QList<RepeaterRequest> repeaterTabs() const;
    // The number of the new tab. Without a name it gets the next number for a name.
    quint64 addRepeaterTab(const RepeaterRequest &request);
    quint64 sendToRepeater(quint64 id, bool edited);
    void saveRepeaterTab(const RepeaterRequest &request);
    void closeRepeaterTab(quint64 tab);
    void repeat(const RepeaterRequest &request, const SendOptions &options);
    void cancelRepeat(quint64 tab);
    QList<quint64> repeaterEntries(quint64 tab) const;
    RepeaterEntry repeaterEntry(quint64 id) const;
    quint64 loadRepeaterEntry(quint64 id, bool response);

    QList<IntruderRequest> intruderTabs() const;
    quint64 addIntruderTab(const QString &name, const QJsonObject &config);
    quint64 sendToIntruder(quint64 id, bool edited);
    void saveIntruderTab(const IntruderRequest &request);
    void closeIntruderTab(quint64 tab);
    // How many requests it will send, or -1 if that cannot be counted.
    static qint64 checkAttack(const QJsonObject &config, QString *error);
    static qint64 payloadCount(const QJsonObject &set, QString *error);
    // Payloads for a quick look.
    static QStringList listNames();
    static QStringList listItems(const QString &name);
    static QJsonObject attackConfig(const Target &target, const QByteArray &request);
    static QByteArray autoMark(const QByteArray &request);
    static QByteArray clearMarks(const QByteArray &request);
    static QStringList hashNames();
    static QString hash(const QString &name, const QByteArray &bytes); // in hex

    quint64 startAttack(const QString &name, const QJsonObject &config, QString *error);
    void setAttackPhase(quint64 id, AttackInfo::Phase phase);
    QList<AttackInfo> attacks() const;
    AttackInfo attack(quint64 id) const;
    void openAttack(quint64 id);
    void closeAttack(quint64 id); // which stops it
    void deleteAttack(quint64 id);
    // `index` tells which payload, match or extract is meant.
    void orderResults(quint64 id, ResultOrder order, int index, bool descending, const QString &text);
    qint64 resultCount(quint64 id) const;
    QList<AttackResult> resultPage(quint64 id, qint64 from, int count) const;
    quint64 loadResult(quint64 id, quint64 number, bool response);

    static QByteArray encode(Codec codec, const QByteArray &bytes);
    // Finds out how it was encoded, and undoes that.
    static QByteArray guess(const QByteArray &bytes, Codec *codec, QString *error);
    quint64 compare(const QByteArray &left, const QByteArray &right, bool words);
    static QByteArray decode(Codec codec, const QByteArray &bytes, QString *error = nullptr);

    // Returns what is wrong with an address, or nothing.
    QString listen(const QStringList &addresses);
    QList<Listener> listeners() const { return m_listeners; }
    void setPassthrough(const QStringList &hosts);
    void setServers(bool http2, const UpstreamProxy &upstream);
    QString setAiAccess(const AiAccess &access); // what went wrong, or nothing
    static QString makeAiToken();
    // For an AI that starts this program. Returns when it has enough.
    static int runAiBridge(const QString &folder);
    void setBodyLimit(quint64 bytes);

    quint64 newProject();
    quint64 openProject(const QString &path);
    quint64 recover(const QString &path);
    quint64 saveAs(const QString &path);
    QString projectPath() const;
    bool isTemporary() const;
    // Temporary projects that were not closed properly.
    QStringList leftovers() const;
    void discardLeftovers();

    // These return what went wrong, or nothing.
    QString exportCertificate(const QString &path) const;
    QString openBrowser(const QString &path);

    void addSamples(int rows);

signals:
    void viewChanged(qint64 count, RowTable table);
    void framesChanged(qint64 count, bool remade); // `remade` if they are others than before
    void siteChanged(bool remade); // and not only larger
    void rowChanged(quint64 id);
    void listening(const QList<Listener> &listeners);
    void storeProblem(const QString &text);
    void storeSolved(); // but what was lost in between is lost
    void filterFailed(const QString &text, RowTable table);
    void heldChanged();
    void interceptChanged(); // the rules, or whether it is on
    void scopeChanged();
    void repeaterTabAdded(quint64 tab);
    void intruderTabAdded(quint64 tab);
    void attackChanged(quint64 id);
    void aiCalled(const QString &tool, const QString &detail, const QString &problem);
    void repeaterDone(quint64 tab, quint64 entry);
    void compared(quint64 request, const QList<CompareSpan> &spans);
    void messageReady(quint64 request, bool isResponse, const MessageView &message);
    // Another project is there, and all ids mean something else now. It comes before projectOpened.
    void projectChanged();
    void projectOpened(quint64 request, const QString &path, bool temporary);
    void failed(quint64 request, const QString &text);

private:
    struct Private;

    CoreClient();
    void fetch();
    quint64 opening(quint64 request);

    std::unique_ptr<Private> d;
    std::shared_ptr<UiWaker::Target> m_target;
    QSet<quint64> m_opening; // the requests that bring another project
    std::array<qint64, 2> m_counts{};
    QList<Listener> m_listeners;
    QList<HeldMessage> m_held;
    InterceptRules m_intercept;
};
