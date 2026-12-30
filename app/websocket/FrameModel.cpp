#include "FrameModel.h"

#include "CoreClient.h"
#include "HistoryModel.h"
#include "Tokens.h"

#include <QDateTime>
#include <QLocale>

using namespace Qt::StringLiterals;

static const int PAGE = 200;

FrameModel::FrameModel(CoreClient *core, QObject *parent) : QAbstractTableModel(parent), m_core(core), m_pages(32)
{
    connect(core, &CoreClient::framesChanged, this, &FrameModel::update);
    connect(themeNotifier(), &ThemeNotifier::changed, this, [this] {
        if (m_count > 0)
            emit dataChanged(index(0, 0), index(m_count - 1, Columns - 1), {Qt::ForegroundRole, Qt::FontRole});
    });
}

int FrameModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : m_count;
}

int FrameModel::columnCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : int(Columns);
}

WsRow FrameModel::row(int row) const
{
    if (row < 0 || row >= m_count)
        return {};
    const int page = row / PAGE;
    QList<WsRow> *rows = m_pages.object(page);
    if (!rows) {
        rows = new QList<WsRow>(m_core->framePage(qint64(page) * PAGE, PAGE));
        m_pages.insert(page, rows);
    }
    return rows->value(row % PAGE);
}

QVariant FrameModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid())
        return {};
    if (role == Qt::TextAlignmentRole)
        return int((index.column() == Number || index.column() == Length ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    if (role == Qt::FontRole)
        return index.column() == Url ? QVariant(tokens().mono) : QVariant();
    if (role != Qt::DisplayRole && role != Qt::ForegroundRole && role != Qt::ToolTipRole)
        return {};
    const WsRow row = this->row(index.row());
    if (role == Qt::ForegroundRole) {
        switch (index.column()) {
        case Direction: return row.outgoing ? tokens().s4 : tokens().s2;
        case Url:
        case Length: return tokens().ink;
        default: return tokens().dim;
        }
    }
    if (role == Qt::ToolTipRole)
        return index.column() == Url ? HistoryModel::plainToolTip(row.url) : QString();
    switch (index.column()) {
    case Number: return QString::number(row.id);
    case Url: return row.url;
    case Direction: return row.outgoing ? tr("→ To server") : tr("← To client");
    case Kind: {
        const QStringList names{tr("Text"), tr("Binary"), tr("Close"), tr("Ping"), tr("Pong")};
        return names.value(row.kind);
    }
    case Length: return QString::number(row.length);
    case Time: return QDateTime::fromMSecsSinceEpoch(row.timeMs).toString(u"HH:mm:ss.zzz"_s);
    case Connection: return QString::number(row.exchange);
    default: return {};
    }
}

QVariant FrameModel::headerData(int section, Qt::Orientation orientation, int role) const
{
    if (orientation != Qt::Horizontal)
        return {};
    if (role == Qt::TextAlignmentRole)
        return int((section == Number || section == Length ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    if (role == Qt::ToolTipRole && section == Connection)
        return tr("The number of its request in the HTTP history");
    if (role != Qt::DisplayRole)
        return {};
    static const QStringList names{tr("#"), tr("URL"), tr("Direction"), tr("Type"), tr("Length"), tr("Time"), tr("WebSocket")};
    return names.value(section);
}

void FrameModel::startAnew()
{
    m_anew = true;
}

void FrameModel::update(qint64 count)
{
    const int now = int(std::min<qint64>(count, std::numeric_limits<int>::max()));
    if (m_anew || now < m_count) {
        m_anew = false;
        beginResetModel();
        m_pages.clear();
        m_count = now;
        endResetModel();
    } else if (now > m_count) {
        beginInsertRows({}, m_count, now - 1);
        m_pages.remove(m_count / PAGE); // It was not full.
        m_count = now;
        endInsertRows();
    }
}
