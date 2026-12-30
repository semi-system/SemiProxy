#pragma once

#include "Types.h"

#include <QAbstractItemModel>

#include <memory>
#include <vector>

class CoreClient;

// The tree of hosts and folders. What is below a place is only fetched when somebody opens it.
class SiteModel : public QAbstractItemModel
{
    Q_OBJECT

public:
    explicit SiteModel(CoreClient *core, QObject *parent = nullptr);
    ~SiteModel() override;

    QModelIndex index(int row, int column, const QModelIndex &parent = {}) const override;
    QModelIndex parent(const QModelIndex &child) const override;
    int rowCount(const QModelIndex &parent = {}) const override;
    int columnCount(const QModelIndex &parent = {}) const override;
    bool hasChildren(const QModelIndex &parent = {}) const override;
    bool canFetchMore(const QModelIndex &parent) const override;
    void fetchMore(const QModelIndex &parent) override;
    QVariant data(const QModelIndex &index, int role = Qt::DisplayRole) const override;

    QString url(const QModelIndex &index) const;
    // The names that lead there, and the other way round. Nothing if it is not there.
    QStringList names(const QModelIndex &index) const;
    QModelIndex find(const QStringList &names);

    void setInScopeOnly(bool on); // needs a reset
    void reset();
    void refresh(); // adds what is new

private:
    struct Node
    {
        SiteItem item;
        Node *parent = nullptr;
        int row = 0;
        bool loaded = false;
        std::vector<std::unique_ptr<Node>> children;
    };

    Node *node(const QModelIndex &index) const;
    QModelIndex indexOf(Node *node) const;
    QStringList names(const Node *node) const;
    void refresh(Node *node);

    CoreClient *m_core;
    std::unique_ptr<Node> m_top;
    bool m_inScope = false;
};
