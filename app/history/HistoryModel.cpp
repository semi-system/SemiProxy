#include "HistoryModel.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QDateTime>
#include <QLocale>

using namespace Qt::StringLiterals;

static const int PAGE = 200;
static const int KEPT_PAGES = 32;

HistoryModel::HistoryModel(CoreClient *core, RowTable table, QObject *parent)
    : QAbstractTableModel(parent), m_core(core), m_table(table), m_pages(KEPT_PAGES)
{
    update(core->count(table));
    connect(core, &CoreClient::viewChanged, this, [this](qint64 count, RowTable table) {
        if (table == m_table)
            update(count);
    });
    connect(core, &CoreClient::rowChanged, this, &HistoryModel::updateRow);
    connect(themeNotifier(), &ThemeNotifier::changed, this, [this] {
        if (m_count > 0)
            emit dataChanged(index(0, 0), index(m_count - 1, Columns - 1), {Qt::ForegroundRole, Qt::BackgroundRole, Qt::FontRole});
    });
}

int HistoryModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : m_count;
}

int HistoryModel::columnCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : int(Columns);
}

HistoryRow HistoryModel::row(int row) const
{
    if (row < 0 || row >= m_count)
        return {};
    const int page = row / PAGE;
    QList<HistoryRow> *rows = m_pages.object(page);
    if (!rows) {
        rows = new QList<HistoryRow>(m_core->page(qint64(page) * PAGE, PAGE, m_table));
        m_pages.insert(page, rows);
    }
    return rows->value(row % PAGE);
}

QVariant HistoryModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid())
        return {};
    const Tokens &t = tokens();
    if (role == Qt::TextAlignmentRole) {
        const bool right = index.column() == Number || index.column() == Length || index.column() == Time;
        return int((right ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    }
    if (role == Qt::FontRole)
        return index.column() == Method || index.column() == Url ? QVariant(t.mono) : QVariant();
    if (role != Qt::DisplayRole && role != Qt::ForegroundRole && role != Qt::BackgroundRole && role != Qt::ToolTipRole)
        return {};

    const HistoryRow row = this->row(index.row());
    if (role == Qt::BackgroundRole)
        return row.color > 0 ? QVariant(highlight(row.color)) : QVariant();
    if (role == Qt::ForegroundRole) {
        switch (index.column()) {
        case Status:
            switch (row.status / 100) {
            case 2: return t.s2;
            case 3: return t.s3;
            case 4: return t.s4;
            case 5: return t.s5;
            default: return row.state == HistoryRow::Failed ? t.s5 : t.dim;
            }
        case Tls:
            if (!row.verifyError.isEmpty())
                return t.s4;
            [[fallthrough]];
        case Number:
        case Mime:
        case Ip:
            return row.color > 0 ? t.ink : t.dim;
        default:
            return t.ink;
        }
    }
    if (role == Qt::ToolTipRole) {
        switch (index.column()) {
        case Number: return tr("Started %1").arg(QLocale().toString(QDateTime::fromMSecsSinceEpoch(row.startedMs), QLocale::ShortFormat));
        case Url: return plainToolTip(row.url);
        case Title: return plainToolTip(row.title);
        case Notes: return plainToolTip(row.notes);
        case Status: return plainToolTip(row.error);
        case Tls: return row.verifyError.isEmpty() ? QString() : plainToolTip(tr("A browser would not trust this certificate: %1").arg(row.verifyError));
        default: return {};
        }
    }
    switch (index.column()) {
    case Number: return QString::number(row.id);
    case Host: return row.url.left(row.url.indexOf(u'/', 8));
    case Method: return row.method;
    case Url: return row.target;
    case Params: return row.params ? u"✓"_s : QString();
    case Edited: return row.edited ? u"✓"_s : QString();
    case Status: return row.status ? QString::number(row.status) : row.state == HistoryRow::Failed ? tr("Error") : QString();
    case Length: return row.status ? QString::number(row.length) : QString();
    case Mime: return row.mime;
    case Title: return row.title;
    case Notes: return row.notes;
    case Tls: return row.tlsVersion;
    case Ip: return row.ip;
    case Time: return row.durationMs >= 0 ? tr("%1 ms").arg(row.durationMs) : row.state == HistoryRow::Running ? u"…"_s : QString();
    default: return {};
    }
}

QString HistoryModel::plainToolTip(const QString &text)
{
    return text.isEmpty() ? QString() : u"<span>"_s + text.left(2000).toHtmlEscaped() + u"</span>"_s;
}

QVariant HistoryModel::headerData(int section, Qt::Orientation orientation, int role) const
{
    if (orientation != Qt::Horizontal)
        return {};
    if (role == Qt::TextAlignmentRole)
        return int((section == Number || section == Length || section == Time ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    if (role != Qt::DisplayRole)
        return {};
    static const QStringList names{tr("#"), tr("Host"), tr("Method"), tr("URL"), tr("Params"), tr("Edited"), tr("Status"),
                                   tr("Length"), tr("MIME"), tr("Title"), tr("Notes"), tr("TLS"), tr("IP"), tr("Time")};
    return names.value(section);
}

void HistoryModel::sort(int column, Qt::SortOrder order)
{
    HistoryFilter filter = m_filter;
    filter.sortBy = SortBy(std::clamp(column, 0, int(Columns) - 1)); // The same order in both.
    filter.descending = order == Qt::DescendingOrder;
    if (filter == m_filter)
        return;
    m_filter = filter;
    m_core->setView(m_filter, m_table);
}

void HistoryModel::setFilter(const HistoryFilter &filter)
{
    const SortBy sortBy = m_filter.sortBy;
    const bool descending = m_filter.descending;
    m_filter = filter;
    m_filter.sortBy = sortBy;
    m_filter.descending = descending;
    m_core->setView(m_filter, m_table);
}

void HistoryModel::update(qint64 count)
{
    const int now = int(std::min<qint64>(count, std::numeric_limits<int>::max()));
    const int more = now - m_count;
    // Usually rows are only added, at the end or, with the newest first, at the start. Everything else stays then.
    const bool grown = m_count > 0 && more > 0;
    const auto take = [&] {
        m_pages.clear();
        m_count = now;
        m_first = m_core->page(0, 1, m_table).value(0).id;
        m_last = m_core->page(now - 1, 1, m_table).value(0).id;
    };
    if (grown && m_core->position(m_first, m_table) == 0 && m_core->position(m_last, m_table) == m_count - 1) {
        beginInsertRows({}, m_count, now - 1);
        take();
        endInsertRows();
    } else if (grown && m_core->position(m_first, m_table) == more && m_core->position(m_last, m_table) == now - 1) {
        beginInsertRows({}, 0, more - 1);
        take();
        endInsertRows();
    } else {
        beginResetModel();
        take();
        endResetModel();
    }
}

void HistoryModel::updateRow(quint64 id)
{
    // What was never fetched is not shown anywhere.
    const QList<int> pages = m_pages.keys();
    for (const int page : pages) {
        const QList<HistoryRow> *rows = m_pages.object(page);
        for (qsizetype i = 0; i < rows->size(); ++i) {
            if (rows->at(i).id != id)
                continue;
            const int row = page * PAGE + int(i);
            m_pages.remove(page);
            if (row < m_count)
                emit dataChanged(index(row, 0), index(row, Columns - 1));
            return;
        }
    }
}
