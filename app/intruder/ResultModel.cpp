#include "ResultModel.h"

#include "CoreClient.h"
#include "Tokens.h"

#include <QJsonArray>

using namespace Qt::StringLiterals;

static const int PAGE = 200;

ResultModel::ResultModel(CoreClient *core, const AttackInfo &attack, QObject *parent)
    : QAbstractTableModel(parent), m_core(core), m_id(attack.id), m_pages(32)
{
    const QString kind = attack.config[u"kind"_s].toString();
    const bool several = kind == u"pitchfork"_s || kind == u"clusterbomb"_s;
    const qsizetype positions = QByteArray::fromBase64(attack.config[u"request"_s].toString().toLatin1()).count("§") / 2;
    m_columns << Column{FixedColumn, Number, tr("#"), ResultOrder::Number};
    for (int i = 0; i < (several ? positions : 1); ++i)
        m_columns << Column{PayloadColumn, i, several ? tr("Payload %1").arg(i + 1) : tr("Payload"), ResultOrder::Payload};
    if (kind == u"sniper"_s && positions > 1)
        m_columns << Column{PositionColumn, 0, tr("Position"), ResultOrder::Position};
    m_columns << Column{FixedColumn, Status, tr("Status"), ResultOrder::Status} << Column{FixedColumn, Length, tr("Length"), ResultOrder::Length}
              << Column{FixedColumn, Time, tr("Time"), ResultOrder::Duration} << Column{FixedColumn, FirstByte, tr("First byte"), ResultOrder::FirstByte};
    int index = 0;
    for (const QJsonValue &match : attack.config[u"matches"_s].toArray())
        m_columns << Column{MatchColumn, index++, match[u"text"_s].toString(), ResultOrder::Matches};
    index = 0;
    for (const QJsonValue &extract : attack.config[u"extracts"_s].toArray())
        m_columns << Column{ExtractColumn, index++, extract.toString(), ResultOrder::Extracts};
    m_columns << Column{FixedColumn, Error, tr("Error"), ResultOrder::Error};
    m_count = int(core->resultCount(m_id));
}

int ResultModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : m_count;
}

int ResultModel::columnCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : int(m_columns.size());
}

AttackResult ResultModel::row(int row) const
{
    if (row < 0 || row >= m_count)
        return {};
    QList<AttackResult> *rows = m_pages.object(row / PAGE);
    if (!rows) {
        rows = new QList<AttackResult>(m_core->resultPage(m_id, qint64(row / PAGE) * PAGE, PAGE));
        m_pages.insert(row / PAGE, rows);
    }
    return rows->value(row % PAGE);
}

int ResultModel::rowOf(quint64 number) const
{
    // In the usual order it is where its number says, or a little before if others are still on their way.
    if (m_order == ResultOrder::Number && m_text.isEmpty() && !m_descending) {
        for (int row = int(std::min<quint64>(number, quint64(std::max(0, m_count - 1)))); row >= 0 && row + 1000 > int(number); --row) {
            if (this->row(row).number == number)
                return row;
        }
        return -1;
    }
    for (const int page : m_pages.keys()) {
        const QList<AttackResult> &rows = *m_pages.object(page);
        for (qsizetype i = 0; i < rows.size(); ++i) {
            if (rows[i].number == number)
                return page * PAGE + int(i);
        }
    }
    return -1;
}

QVariant ResultModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid())
        return {};
    const Column &column = m_columns[index.column()];
    const bool amount = column.kind == FixedColumn && column.index != Status && column.index != Error;
    if (role == Qt::TextAlignmentRole)
        return int((amount ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    if (role == Qt::FontRole)
        return column.kind == PayloadColumn || column.kind == ExtractColumn ? QVariant(tokens().mono) : QVariant();
    if (role != Qt::DisplayRole && role != Qt::ForegroundRole)
        return {};
    const AttackResult row = this->row(index.row());
    if (role == Qt::ForegroundRole) {
        const Tokens &t = tokens();
        if (column.kind == FixedColumn && column.index == Status) {
            switch (row.status / 100) {
            case 2: return t.s2;
            case 3: return t.s3;
            case 4: return t.s4;
            case 5: return t.s5;
            default: return t.dim;
            }
        }
        if (column.kind == FixedColumn && column.index == Error)
            return t.s5;
        return column.kind == FixedColumn && column.index == Number ? t.dim : t.ink;
    }
    switch (column.kind) {
    case PayloadColumn: return row.payloads.value(column.index);
    case PositionColumn: return row.position < 0 ? QString() : QString::number(row.position + 1);
    case MatchColumn: return row.matches.value(column.index) ? u"✓"_s : QString();
    case ExtractColumn: return row.extracts.value(column.index);
    case FixedColumn: break;
    }
    switch (column.index) {
    case Number: return QString::number(row.number);
    case Status: return row.status ? QString::number(row.status) : QString();
    case Length: return row.status ? QString::number(row.length) : QString();
    case Time: return tr("%1 ms").arg(row.durationMs);
    case FirstByte: return row.firstByteMs < 0 ? QString() : tr("%1 ms").arg(row.firstByteMs);
    default: return row.error;
    }
}

QVariant ResultModel::headerData(int section, Qt::Orientation orientation, int role) const
{
    if (orientation != Qt::Horizontal || section < 0 || section >= m_columns.size())
        return {};
    const Column &column = m_columns[section];
    if (role == Qt::TextAlignmentRole) {
        const bool amount = column.kind == FixedColumn && column.index != Status && column.index != Error;
        return int((amount ? Qt::AlignRight : Qt::AlignLeft) | Qt::AlignVCenter);
    }
    return role == Qt::DisplayRole ? QVariant(column.name) : QVariant();
}

void ResultModel::sort(int column, Qt::SortOrder order)
{
    if (column < 0 || column >= m_columns.size())
        return;
    m_order = m_columns[column].order;
    m_index = m_columns[column].kind == FixedColumn ? 0 : m_columns[column].index;
    m_descending = order == Qt::DescendingOrder;
    m_core->orderResults(m_id, m_order, m_index, m_descending, m_text);
}

void ResultModel::setText(const QString &text)
{
    m_text = text;
    m_core->orderResults(m_id, m_order, m_index, m_descending, m_text);
}

void ResultModel::refresh()
{
    beginResetModel();
    m_pages.clear();
    m_count = int(m_core->resultCount(m_id));
    endResetModel();
}
