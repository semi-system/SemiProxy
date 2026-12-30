#include "CoreClient.h"

#include "semi_bridge_cxx/lib.h"

#include <exception>

struct CoreClient::Private
{
    rust::Box<semi::Core> core;
};

static QString text(const rust::String &value)
{
    return QString::fromUtf8(value.data(), qsizetype(value.size()));
}

static rust::String text(const QString &value)
{
    // A lone surrogate, which no file name that can be saved has, becomes a question mark.
    const QByteArray utf8 = value.toUtf8();
    return rust::String(utf8.constData(), size_t(utf8.size()));
}

static QByteArray bytes(const rust::Vec<uint8_t> &value)
{
    return QByteArray(reinterpret_cast<const char *>(value.data()), qsizetype(value.size()));
}

static rust::Vec<rust::String> list(const QStringList &values)
{
    rust::Vec<rust::String> result;
    for (const QString &value : values)
        result.push_back(text(value));
    return result;
}

static HistoryRow historyRow(const semi::RowItem &item)
{
    HistoryRow row;
    row.id = item.id;
    row.host = text(item.host);
    row.method = text(item.method);
    row.target = text(item.target);
    row.url = text(item.url);
    row.params = item.params;
    row.edited = item.edited;
    row.status = item.status;
    row.length = item.length;
    row.mime = text(item.mime);
    row.title = text(item.title);
    row.notes = text(item.notes);
    row.color = item.color;
    row.tlsVersion = text(item.tls_version);
    row.ip = text(item.ip);
    row.startedMs = item.started_ms;
    row.durationMs = item.duration_ms;
    row.state = HistoryRow::State(item.state);
    row.error = text(item.error);
    row.verifyError = text(item.verify_error);
    return row;
}

// Runs something that may fail, and returns the reason or nothing.
template<typename Call>
static QString attempt(Call call)
{
    try {
        call();
        return {};
    } catch (const std::exception &error) {
        return QString::fromUtf8(error.what());
    }
}

CoreClient::CoreClient() = default;

CoreClient::~CoreClient()
{
    // First, so that nothing comes any more while the core ends.
    if (m_target)
        m_target->detach();
}

std::unique_ptr<CoreClient> CoreClient::open(const QString &folder, QString *error)
{
    qRegisterMetaType<MessageView>();
    qRegisterMetaType<QList<Listener>>();
    std::unique_ptr<CoreClient> client(new CoreClient);
    client->m_target = std::make_shared<UiWaker::Target>(client.get(), [client = client.get()] { client->fetch(); });
    const QString reason = attempt([&] {
        client->d.reset(new Private{semi::open_core(std::make_unique<UiWaker>(client->m_target), std::string(text(folder)))});
    });
    if (reason.isEmpty())
        return client;
    if (error)
        *error = reason;
    return nullptr;
}

void CoreClient::fetch()
{
    for (const semi::EventItem &item : d->core->poll()) {
        switch (item.kind) {
        case semi::EventKind::ViewChanged:
            m_count = qint64(item.number);
            emit viewChanged(m_count);
            break;
        case semi::EventKind::RowChanged:
            emit rowChanged(item.number);
            break;
        case semi::EventKind::Listening:
            m_listeners.clear();
            for (const semi::ListenItem &listener : item.listeners)
                m_listeners.append({text(listener.address), listener.port, text(listener.error)});
            emit listening(m_listeners);
            break;
        case semi::EventKind::StoreProblem:
            emit storeProblem(text(item.text));
            break;
        case semi::EventKind::StoreSolved:
            emit storeSolved();
            break;
        case semi::EventKind::FilterFailed:
            emit filterFailed(text(item.text));
            break;
        case semi::EventKind::MessageReady:
            emit messageReady(item.number, item.response, {bytes(item.head), bytes(item.body), bytes(item.pretty), text(item.text)});
            break;
        case semi::EventKind::ProjectOpened:
            if (m_opening.remove(item.number)) {
                m_count = 0;
                emit viewChanged(0);
                emit projectChanged();
            }
            emit projectOpened(item.number, text(item.text), item.temporary);
            break;
        case semi::EventKind::Failed:
            m_opening.remove(item.number);
            emit failed(item.number, text(item.text));
            break;
        }
    }
}

QList<Browser> CoreClient::findBrowsers()
{
    QList<Browser> browsers;
    for (const semi::BrowserItem &item : semi::find_browsers())
        browsers.append({text(item.name), text(item.path)});
    return browsers;
}

void CoreClient::setView(const HistoryFilter &filter)
{
    d->core->set_view({text(filter.text), filter.regex, filter.bodies, filter.statuses, filter.mimes, semi::ColumnItem(filter.sortBy),
                       filter.descending});
}

qint64 CoreClient::total() const
{
    return qint64(d->core->total());
}

QList<HistoryRow> CoreClient::page(qint64 from, int count) const
{
    QList<HistoryRow> rows;
    for (const semi::RowItem &item : d->core->page(quint64(std::max<qint64>(0, from)), quint32(std::max(0, count))))
        rows.append(historyRow(item));
    return rows;
}

qint64 CoreClient::position(quint64 id) const
{
    return d->core->position(id);
}

quint64 CoreClient::loadMessage(quint64 id, bool response)
{
    return d->core->load_message(id, response);
}

void CoreClient::annotate(quint64 id, const QString &notes, int color)
{
    d->core->annotate(id, text(notes), quint8(color));
}

QString CoreClient::copyAsCurl(quint64 id) const
{
    QString command;
    attempt([&] { command = text(d->core->copy_as_curl(id)); });
    return command;
}

QString CoreClient::listen(const QStringList &addresses)
{
    return attempt([&] { d->core->listen(list(addresses)); });
}

void CoreClient::setPassthrough(const QStringList &hosts)
{
    d->core->set_passthrough(list(hosts));
}

void CoreClient::setBodyLimit(quint64 bytes)
{
    d->core->set_body_limit(bytes);
}

quint64 CoreClient::opening(quint64 request)
{
    m_opening.insert(request);
    return request;
}

quint64 CoreClient::newProject()
{
    return opening(d->core->new_project());
}

quint64 CoreClient::openProject(const QString &path)
{
    return opening(d->core->open_project(text(path)));
}

quint64 CoreClient::recover(const QString &path)
{
    return opening(d->core->recover(text(path)));
}

quint64 CoreClient::saveAs(const QString &path)
{
    return d->core->save_as(text(path));
}

QString CoreClient::projectPath() const
{
    return text(d->core->project_path());
}

bool CoreClient::isTemporary() const
{
    return d->core->is_temporary();
}

QStringList CoreClient::leftovers() const
{
    QStringList paths;
    for (const rust::String &path : d->core->leftovers())
        paths << text(path);
    return paths;
}

void CoreClient::discardLeftovers()
{
    d->core->discard_leftovers();
}

QString CoreClient::exportCertificate(const QString &path) const
{
    return attempt([&] { d->core->export_certificate(text(path)); });
}

QString CoreClient::openBrowser(const QString &path)
{
    return attempt([&] { d->core->open_browser(text(path)); });
}

void CoreClient::addSamples(int rows)
{
    d->core->add_samples(quint32(std::max(0, rows)));
}
