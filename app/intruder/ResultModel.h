#pragma once

#include "Types.h"

#include <QAbstractTableModel>
#include <QCache>

class CoreClient;

// The results of an attack. Its columns depend on what the attack looks for.
class ResultModel : public QAbstractTableModel
{
    Q_OBJECT

public:
    enum Fixed { Number, Status, Length, Time, FirstByte, Error, FixedColumns };

    ResultModel(CoreClient *core, const AttackInfo &attack, QObject *parent = nullptr);

    int rowCount(const QModelIndex &parent = {}) const override;
    int columnCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role = Qt::DisplayRole) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role = Qt::DisplayRole) const override;
    void sort(int column, Qt::SortOrder order) override;

    void setText(const QString &text); // only results that have all of its words
    AttackResult row(int row) const;
    int rowOf(quint64 number) const; // -1 if it is not among those that were fetched
    void refresh();

private:
    enum Kind { FixedColumn, PayloadColumn, PositionColumn, MatchColumn, ExtractColumn };
    struct Column
    {
        Kind kind;
        int index;
        QString name;
        ResultOrder order;
    };

    CoreClient *m_core;
    quint64 m_id;
    QList<Column> m_columns;
    ResultOrder m_order = ResultOrder::Number;
    int m_index = 0; // which of several payloads, matches or extracts
    bool m_descending = false;
    QString m_text;
    int m_count = 0;
    mutable QCache<int, QList<AttackResult>> m_pages;
};
