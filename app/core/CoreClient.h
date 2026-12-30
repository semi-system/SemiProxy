#pragma once

#include "Types.h"
#include "UiWaker.h"

#include <QObject>
#include <QSet>

#include <memory>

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

    void setView(const HistoryFilter &filter);
    qint64 count() const { return m_count; }
    qint64 total() const; // without the filter
    QList<HistoryRow> page(qint64 from, int count) const;
    qint64 position(quint64 id) const; // in the current view, or -1
    quint64 loadMessage(quint64 id, bool response);
    void annotate(quint64 id, const QString &notes, int color);
    QString copyAsCurl(quint64 id) const;

    // Returns what is wrong with an address, or nothing.
    QString listen(const QStringList &addresses);
    QList<Listener> listeners() const { return m_listeners; }
    void setPassthrough(const QStringList &hosts);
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
    void viewChanged(qint64 count);
    void rowChanged(quint64 id);
    void listening(const QList<Listener> &listeners);
    void storeProblem(const QString &text);
    void storeSolved(); // but what was lost in between is lost
    void filterFailed(const QString &text);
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
    qint64 m_count = 0;
    QList<Listener> m_listeners;
};
