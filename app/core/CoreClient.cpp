#include "CoreClient.h"

#include "semi_bridge_cxx/lib.h"

#include <QJsonArray>
#include <QJsonDocument>

#include <exception>

using namespace Qt::StringLiterals;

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

static rust::Slice<const uint8_t> slice(const QByteArray &value)
{
    return {reinterpret_cast<const uint8_t *>(value.constData()), size_t(value.size())};
}

static semi::TargetItem targetItem(const Target &target)
{
    return {text(target.host), target.port, target.tls, target.otherSni, text(target.sni)};
}

static Target targetOf(const semi::TargetItem &item)
{
    return {text(item.host), item.port, item.tls, item.other_sni, text(item.sni)};
}

static semi::TabItem tabItem(const RepeaterRequest &request)
{
    rust::Vec<uint8_t> bytes;
    bytes.reserve(size_t(request.request.size()));
    for (const char byte : request.request)
        bytes.push_back(uint8_t(byte));
    return {request.id, text(request.name), targetItem(request.target), std::move(bytes)};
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
            m_counts[size_t(item.table)] = qint64(item.number);
            emit viewChanged(qint64(item.number), RowTable(item.table));
            break;
        case semi::EventKind::FramesChanged:
            emit framesChanged(qint64(item.number));
            break;
        case semi::EventKind::SiteChanged:
            emit siteChanged(item.remade);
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
            emit filterFailed(text(item.text), RowTable(item.table));
            break;
        case semi::EventKind::HeldChanged:
            m_held.clear();
            for (const semi::HeldItem &held : d->core->held())
                m_held.append({held.id, held.exchange, held.response, text(held.method), text(held.url), held.status, held.length, held.since_ms});
            emit heldChanged();
            break;
        case semi::EventKind::AttackChanged:
            emit attackChanged(item.number);
            break;
        case semi::EventKind::RepeaterDone:
            emit repeaterDone(item.number, item.entry);
            break;
        case semi::EventKind::MessageReady:
            emit messageReady(item.number, item.response, {bytes(item.head), bytes(item.body), bytes(item.pretty), text(item.text), item.versions});
            break;
        case semi::EventKind::RepeaterTabAdded:
            emit repeaterTabAdded(item.number);
            break;
        case semi::EventKind::AiCalled:
            emit aiCalled(text(item.tool), text(item.detail), text(item.text));
            break;
        case semi::EventKind::Compared: {
            QList<CompareSpan> spans;
            for (const semi::SpanItem &span : item.spans)
                spans.append({CompareSpan::Kind(span.difference), qint64(span.left_end), qint64(span.right_end)});
            emit compared(item.number, spans);
            break;
        }
        case semi::EventKind::ProjectOpened:
            if (m_opening.remove(item.number)) {
                m_counts = {};
                emit viewChanged(0, RowTable::History);
                emit viewChanged(0, RowTable::SiteMap);
                emit projectChanged();
                emit framesChanged(0);
                emit scopeChanged();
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

void CoreClient::setView(const HistoryFilter &filter, RowTable table)
{
    d->core->set_view(semi::TableItem(table), {text(filter.text), filter.regex, filter.bodies, filter.statuses, filter.mimes, filter.inScope, semi::ColumnItem(filter.sortBy),
                       filter.descending, text(filter.under)});
}

qint64 CoreClient::total() const
{
    return qint64(d->core->total());
}

QList<HistoryRow> CoreClient::page(qint64 from, int count, RowTable table) const
{
    QList<HistoryRow> rows;
    for (const semi::RowItem &item : d->core->page(semi::TableItem(table), quint64(std::max<qint64>(0, from)), quint32(std::max(0, count))))
        rows.append(historyRow(item));
    return rows;
}

qint64 CoreClient::position(quint64 id, RowTable table) const
{
    return d->core->position(semi::TableItem(table), id);
}

quint64 CoreClient::loadMessage(quint64 id, bool response, bool edited)
{
    return d->core->load_message(id, response, edited);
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

void CoreClient::filterFrames(const QString &filter, bool inScope)
{
    d->core->frames_filter(text(filter), inScope);
}

QList<WsRow> CoreClient::framePage(qint64 from, int count) const
{
    QList<WsRow> rows;
    for (const semi::FrameItem &item : d->core->frames_page(quint64(std::max<qint64>(0, from)), quint32(std::max(0, count))))
        rows.append({item.id, item.exchange, text(item.url), item.outgoing, WsRow::Kind(item.kind), item.length, item.time_ms});
    return rows;
}

quint64 CoreClient::loadFrame(quint64 id)
{
    return d->core->load_frame(id);
}

void CoreClient::setIntercept(const InterceptRules &rules)
{
    m_intercept = rules;
    d->core->configure_intercept({rules.enabled, rules.responses, rules.inScopeOnly, rules.skipStatic});
    emit interceptChanged();
}

QByteArray CoreClient::heldContent(quint64 id) const
{
    return bytes(d->core->held_content(id));
}

void CoreClient::forward(quint64 id, const std::optional<QByteArray> &edited, bool holdResponse)
{
    d->core->forward(id, edited.has_value(), slice(edited.value_or(QByteArray())), holdResponse);
}

void CoreClient::dropHeld(quint64 id)
{
    d->core->drop_held(id);
}

void CoreClient::forwardAll()
{
    d->core->forward_all();
}

QList<ScopeRule> CoreClient::scope() const
{
    QList<ScopeRule> rules;
    for (const semi::ScopeItem &rule : d->core->scope())
        rules.append({rule.enabled, rule.include, text(rule.text), rule.regex});
    return rules;
}

void CoreClient::setScope(const QList<ScopeRule> &rules)
{
    rust::Vec<semi::ScopeItem> items;
    for (const ScopeRule &rule : rules)
        items.push_back({rule.enabled, rule.include, text(rule.text), rule.regex});
    d->core->set_scope(std::move(items));
    emit scopeChanged();
}

void CoreClient::addToScope(const QString &start, bool include)
{
    const ScopeRule rule{true, include, start, false};
    QList<ScopeRule> rules = scope();
    // Excluding wins, so what was excluded before has to go to be in scope again.
    if (include)
        rules.removeIf([&](const ScopeRule &other) { return !other.include && !other.regex && other.text == start; });
    if (!rules.contains(rule))
        rules << rule;
    setScope(rules);
}

QList<SiteItem> CoreClient::siteChildren(const QStringList &names, bool inScopeOnly) const
{
    QList<SiteItem> items;
    for (const semi::SiteItem &item : d->core->site_children(list(names), inScopeOnly))
        items.append({text(item.name), text(item.url), item.has_children, item.requested});
    return items;
}

bool CoreClient::isInScope(const QString &url) const
{
    return d->core->in_scope(text(url));
}

QString CoreClient::scopeProblem(const ScopeRule &rule)
{
    return text(semi::scope_problem({rule.enabled, rule.include, text(rule.text), rule.regex}));
}

QList<RepeaterRequest> CoreClient::repeaterTabs() const
{
    QList<RepeaterRequest> tabs;
    for (const semi::TabItem &tab : d->core->repeater_tabs())
        tabs.append({tab.id, text(tab.name), targetOf(tab.target), bytes(tab.request)});
    return tabs;
}

quint64 CoreClient::addRepeaterTab(const RepeaterRequest &request)
{
    quint64 tab = 0;
    const QString error = attempt([&] { tab = d->core->repeater_add(text(request.name), targetItem(request.target), slice(request.request)); });
    if (error.isEmpty())
        emit repeaterTabAdded(tab);
    else
        emit storeProblem(error);
    return tab;
}

quint64 CoreClient::sendToRepeater(quint64 id, bool edited)
{
    quint64 tab = 0;
    const QString error = attempt([&] { tab = d->core->repeater_from(id, edited); });
    if (error.isEmpty())
        emit repeaterTabAdded(tab);
    else
        emit storeProblem(error);
    return tab;
}

void CoreClient::saveRepeaterTab(const RepeaterRequest &request)
{
    if (const QString error = attempt([&] { d->core->repeater_save(tabItem(request)); }); !error.isEmpty())
        emit storeProblem(error);
}

void CoreClient::closeRepeaterTab(quint64 tab)
{
    if (const QString error = attempt([&] { d->core->repeater_close(tab); }); !error.isEmpty())
        emit storeProblem(error);
}

void CoreClient::repeat(const RepeaterRequest &request, const SendOptions &options)
{
    d->core->repeater_send(tabItem(request), {options.updateLength, options.closeConnection, semi::RedirectItem(options.redirects)});
}

void CoreClient::cancelRepeat(quint64 tab)
{
    d->core->repeater_cancel(tab);
}

QList<quint64> CoreClient::repeaterEntries(quint64 tab) const
{
    QList<quint64> entries;
    for (const uint64_t entry : d->core->repeater_entries(tab))
        entries.append(entry);
    return entries;
}

RepeaterEntry CoreClient::repeaterEntry(quint64 id) const
{
    RepeaterEntry entry;
    attempt([&] {
        const semi::EntryItem item = d->core->repeater_entry(id);
        entry = {item.id, targetOf(item.target), item.status, item.length, text(item.tls_version), text(item.ip), int(item.total_ms),
                 int(item.redirects), text(item.problem), item.sent_ms};
    });
    return entry;
}

quint64 CoreClient::loadRepeaterEntry(quint64 id, bool response)
{
    return d->core->load_entry(id, response);
}

static rust::String json(const QJsonObject &object)
{
    const QByteArray utf8 = QJsonDocument(object).toJson(QJsonDocument::Compact);
    return rust::String(utf8.constData(), size_t(utf8.size()));
}

static QJsonObject object(const rust::String &json)
{
    return QJsonDocument::fromJson(QByteArray(json.data(), qsizetype(json.size()))).object();
}

static AttackInfo attackInfo(const semi::AttackItem &item)
{
    return {item.id, text(item.name), AttackInfo::Phase(item.phase), item.total, item.sent, item.failed, item.started_ms, text(item.problem),
            object(item.config)};
}

static QStringList texts(const rust::Vec<rust::String> &values)
{
    QStringList list;
    for (const rust::String &value : values)
        list << text(value);
    return list;
}

static const QStringList partNames{u"firstline"_s, u"header"_s, u"body"_s};

static QJsonObject ruleObject(const ReplaceRule &rule)
{
    return {{u"enabled"_s, rule.enabled}, {u"side"_s, rule.response ? u"response"_s : u"request"_s},
            {u"part"_s, partNames[rule.part]}, {u"find"_s, rule.find},
            {u"with"_s, rule.with}, {u"regex"_s, rule.regex},
            {u"comment"_s, rule.comment}};
}

QList<ReplaceRule> CoreClient::replaceRules(bool *inScopeOnly) const
{
    const QJsonObject all = object(d->core->replace_rules());
    if (inScopeOnly)
        *inScopeOnly = all[u"in_scope_only"_s].toBool();
    QList<ReplaceRule> rules;
    for (const QJsonValue &rule : all[u"rules"_s].toArray())
        rules.append({rule[u"enabled"_s].toBool(), rule[u"side"_s] == u"response"_s,
                      ReplaceRule::Part(qMax(0, partNames.indexOf(rule[u"part"_s].toString()))), rule[u"find"_s].toString(),
                      rule[u"with"_s].toString(), rule[u"regex"_s].toBool(), rule[u"comment"_s].toString()});
    return rules;
}

void CoreClient::setReplaceRules(const QList<ReplaceRule> &rules, bool inScopeOnly)
{
    QJsonArray items;
    for (const ReplaceRule &rule : rules)
        items.append(ruleObject(rule));
    d->core->set_replace_rules(json({{u"rules"_s, items}, {u"in_scope_only"_s, inScopeOnly}}));
}

QString CoreClient::replaceProblem(const ReplaceRule &rule)
{
    return text(semi::replace_problem(json({{u"rules"_s, QJsonArray{ruleObject(rule)}}, {u"in_scope_only"_s, false}})));
}

QList<IntruderRequest> CoreClient::intruderTabs() const
{
    QList<IntruderRequest> tabs;
    for (const semi::IntruderItem &tab : d->core->intruder_tabs())
        tabs.append({tab.id, text(tab.name), object(tab.config)});
    return tabs;
}

quint64 CoreClient::addIntruderTab(const QString &name, const QJsonObject &config)
{
    quint64 tab = 0;
    const QString error = attempt([&] { tab = d->core->intruder_add(text(name), json(config)); });
    if (error.isEmpty())
        emit intruderTabAdded(tab);
    else
        emit storeProblem(error);
    return tab;
}

quint64 CoreClient::sendToIntruder(quint64 id, bool edited)
{
    quint64 tab = 0;
    const QString error = attempt([&] { tab = d->core->intruder_from(id, edited); });
    if (error.isEmpty())
        emit intruderTabAdded(tab);
    else
        emit storeProblem(error);
    return tab;
}

void CoreClient::saveIntruderTab(const IntruderRequest &request)
{
    if (const QString error = attempt([&] { d->core->intruder_save({request.id, text(request.name), json(request.config)}); }); !error.isEmpty())
        emit storeProblem(error);
}

void CoreClient::closeIntruderTab(quint64 tab)
{
    if (const QString error = attempt([&] { d->core->intruder_close(tab); }); !error.isEmpty())
        emit storeProblem(error);
}

qint64 CoreClient::checkAttack(const QJsonObject &config, QString *error)
{
    qint64 total = -1;
    const QString reason = attempt([&] { total = semi::intruder_check(json(config)); });
    if (error)
        *error = reason;
    return total;
}

qint64 CoreClient::payloadCount(const QJsonObject &set, QString *error)
{
    qint64 count = 0;
    *error = attempt([&] { count = semi::payload_count(json(set)); });
    return count;
}

QStringList CoreClient::listNames()
{
    return texts(semi::list_names());
}

QStringList CoreClient::listItems(const QString &name)
{
    return texts(semi::list_items(text(name)));
}

QJsonObject CoreClient::attackConfig(const Target &target, const QByteArray &request)
{
    return object(semi::intruder_config(targetItem(target), slice(request)));
}

QByteArray CoreClient::autoMark(const QByteArray &request)
{
    return bytes(semi::auto_mark(slice(request)));
}

QByteArray CoreClient::clearMarks(const QByteArray &request)
{
    return bytes(semi::clear_marks(slice(request)));
}

QStringList CoreClient::hashNames()
{
    return texts(semi::hash_names());
}

QString CoreClient::hash(const QString &name, const QByteArray &bytes)
{
    return text(semi::hash(text(name), slice(bytes)));
}

QByteArray CoreClient::guess(const QByteArray &value, Codec *codec, QString *error)
{
    QByteArray decoded;
    auto item = semi::CodecItem::Url;
    *error = attempt([&] { decoded = bytes(semi::guess(slice(value), item)); });
    *codec = Codec(item);
    return decoded;
}

quint64 CoreClient::compare(const QByteArray &left, const QByteArray &right, bool words)
{
    return d->core->compare(slice(left), slice(right), words);
}

quint64 CoreClient::startAttack(const QString &name, const QJsonObject &config, QString *error)
{
    quint64 id = 0;
    const QString reason = attempt([&] { id = d->core->attack_start(text(name), json(config)); });
    if (error)
        *error = reason;
    return id;
}

void CoreClient::setAttackPhase(quint64 id, AttackInfo::Phase phase)
{
    d->core->attack_set_phase(id, semi::PhaseItem(phase));
}

QList<AttackInfo> CoreClient::attacks() const
{
    QList<AttackInfo> attacks;
    for (const semi::AttackItem &item : d->core->attacks())
        attacks.append(attackInfo(item));
    return attacks;
}

AttackInfo CoreClient::attack(quint64 id) const
{
    AttackInfo info;
    attempt([&] { info = attackInfo(d->core->attack(id)); });
    return info;
}

void CoreClient::openAttack(quint64 id)
{
    attempt([&] { d->core->attack_open(id); });
}

void CoreClient::closeAttack(quint64 id)
{
    d->core->attack_close(id);
}

void CoreClient::deleteAttack(quint64 id)
{
    if (const QString error = attempt([&] { d->core->attack_delete(id); }); !error.isEmpty())
        emit storeProblem(error);
}

void CoreClient::orderResults(quint64 id, ResultOrder order, int index, bool descending, const QString &words)
{
    d->core->attack_view(id, semi::ResultColumnItem(order), quint32(index), descending, text(words));
}

qint64 CoreClient::resultCount(quint64 id) const
{
    return qint64(d->core->attack_count(id));
}

QList<AttackResult> CoreClient::resultPage(quint64 id, qint64 from, int count) const
{
    QList<AttackResult> results;
    for (const semi::ResultItem &item : d->core->attack_page(id, quint64(std::max<qint64>(0, from)), quint32(std::max(0, count)))) {
        AttackResult result{item.number, item.position, texts(item.payloads), item.status, item.length, int(item.duration_ms),
                            item.first_byte_ms, text(item.error), {}, texts(item.extracts)};
        for (const bool match : item.matches)
            result.matches.append(match);
        results.append(result);
    }
    return results;
}

quint64 CoreClient::loadResult(quint64 id, quint64 number, bool response)
{
    return d->core->load_result(id, number, response);
}

QByteArray CoreClient::encode(Codec codec, const QByteArray &value)
{
    return bytes(semi::encode(semi::CodecItem(codec), slice(value)));
}

QByteArray CoreClient::decode(Codec codec, const QByteArray &value, QString *error)
{
    QByteArray decoded;
    const QString reason = attempt([&] { decoded = bytes(semi::decode(semi::CodecItem(codec), slice(value))); });
    if (error)
        *error = reason;
    return decoded;
}

QString CoreClient::listen(const QStringList &addresses)
{
    return attempt([&] { d->core->listen(list(addresses)); });
}

void CoreClient::setServers(bool http2, const UpstreamProxy &upstream)
{
    d->core->set_servers(http2, {upstream.on ? text(upstream.host) : rust::String(), upstream.port, upstream.socks, text(upstream.user), text(upstream.password), list(upstream.except)});
}

QString CoreClient::setAiAccess(const AiAccess &access)
{
    if (access.on)
        return attempt([&] { d->core->ai_start(access.port, text(access.token), access.send, access.hideSecrets); });
    d->core->ai_stop();
    return {};
}

QString CoreClient::makeAiToken()
{
    return text(semi::ai_token());
}

int CoreClient::runAiBridge(const QString &folder)
{
    return attempt([&] { semi::ai_bridge(text(folder)); }).isEmpty() ? 0 : 1;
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
