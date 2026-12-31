#pragma once

#include <QWidget>

class CoreClient;
class HistoryPage;
class QPushButton;
class QSplitter;
class QTimer;
class QTreeView;
class SiteModel;

// The hosts and folders that were seen, and what was asked for in the one that is chosen.
class SiteMapPage : public QWidget
{
    Q_OBJECT

public:
    explicit SiteMapPage(CoreClient *core, QWidget *parent = nullptr);
    ~SiteMapPage() override;

    HistoryPage *requests() const { return m_requests; }

private:
    void remake();
    void openMenu(const QPoint &place);

    CoreClient *m_core;
    SiteModel *m_model;
    QTreeView *m_tree;
    QPushButton *m_inScope;
    HistoryPage *m_requests;
    QSplitter *m_split;
    QTimer *m_refresh;
};
