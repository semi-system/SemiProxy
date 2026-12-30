#pragma once

#include "Types.h"

#include <QAbstractTableModel>
#include <QCache>

class CoreClient;

// The rows of the core. Only what is looked at is ever fetched.
class HistoryModel : public QAbstractTableModel
{
    Q_OBJECT

public:
    enum Column { Number, Host, Method, Url, Params, Edited, Status, Length, Mime, Title, Notes, Tls, Ip, Time, Columns };

    HistoryModel(CoreClient *core, RowTable table, QObject *parent = nullptr);

    int rowCount(const QModelIndex &parent = {}) const override;
    int columnCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role = Qt::DisplayRole) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role = Qt::DisplayRole) const override;
    void sort(int column, Qt::SortOrder order) override;

    HistoryRow row(int row) const;
    // Text as it is, although tooltips can be pages.
    static QString plainToolTip(const QString &text);
    // The text, whatever order there is, and the kinds. The order stays.
    void setFilter(const HistoryFilter &filter);
    const HistoryFilter &filter() const { return m_filter; }

private:
    void update(qint64 count);
    void updateRow(quint64 id);

    CoreClient *m_core;
    const RowTable m_table;
    HistoryFilter m_filter;
    int m_count = 0;
    quint64 m_first = 0, m_last = 0; // the ids at both ends
    mutable QCache<int, QList<HistoryRow>> m_pages;
};
