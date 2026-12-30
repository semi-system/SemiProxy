#pragma once

#include "Types.h"

#include <QAbstractTableModel>
#include <QCache>

class CoreClient;

// The messages of WebSockets, in the order in which they came. Only what is looked at is ever fetched.
class FrameModel : public QAbstractTableModel
{
    Q_OBJECT

public:
    enum Column { Number, Url, Direction, Kind, Length, Time, Connection, Columns };

    explicit FrameModel(CoreClient *core, QObject *parent = nullptr);

    int rowCount(const QModelIndex &parent = {}) const override;
    int columnCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role = Qt::DisplayRole) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role = Qt::DisplayRole) const override;

    WsRow row(int row) const;
    void startAnew(); // with other rows than before

private:
    void update(qint64 count);

    CoreClient *m_core;
    int m_count = 0;
    bool m_anew = true;
    mutable QCache<int, QList<WsRow>> m_pages;
};
