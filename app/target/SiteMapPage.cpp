#include "SiteMapPage.h"

#include "CoreClient.h"
#include "HistoryPage.h"
#include "SiteModel.h"
#include "Tokens.h"

#include <QClipboard>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QMenu>
#include <QPushButton>
#include <QSettings>
#include <QSplitter>
#include <QTimer>
#include <QTreeView>
#include <QVBoxLayout>

using namespace Qt::StringLiterals;

SiteMapPage::SiteMapPage(CoreClient *core, QWidget *parent)
    : QWidget(parent), m_core(core), m_model(new SiteModel(core, this)), m_tree(new QTreeView), m_inScope(new QPushButton(tr("In scope"))),
      m_requests(new HistoryPage(core, RowTable::SiteMap)), m_split(new QSplitter), m_refresh(new QTimer(this))
{
    m_tree->setModel(m_model);
    m_tree->setHeaderHidden(true);
    m_tree->setFrameShape(QFrame::NoFrame);
    m_tree->setUniformRowHeights(true);
    m_tree->setIndentation(16);
    m_tree->setIconSize({16, 16});
    m_tree->setContextMenuPolicy(Qt::CustomContextMenu);
    m_tree->header()->setSectionResizeMode(QHeaderView::ResizeToContents);
    m_tree->header()->setStretchLastSection(false);
    m_inScope->setObjectName(u"treeInScope"_s);
    m_inScope->setCheckable(true);
    m_inScope->setToolTip(tr("Show only hosts and folders that are in scope"));
    auto *all = new QPushButton(tr("Everything"));
    all->setObjectName(u"everything"_s);
    all->setToolTip(tr("Show the requests of all hosts"));

    auto *left = new QWidget;
    auto *bar = new QHBoxLayout;
    bar->setContentsMargins(12, 7, 12, 7);
    bar->setSpacing(tokens().gap);
    bar->addWidget(all);
    bar->addStretch();
    bar->addWidget(m_inScope);
    auto *column = new QVBoxLayout(left);
    column->setContentsMargins(0, 0, 0, 0);
    column->setSpacing(0);
    column->addLayout(bar);
    column->addWidget(m_tree, 1);

    m_split->setChildrenCollapsible(false);
    m_split->addWidget(left);
    m_split->addWidget(m_requests);
    m_split->setStretchFactor(0, 0);
    m_split->setStretchFactor(1, 1);
    m_split->setSizes({320, 1100});
    m_split->restoreState(QSettings().value(u"siteMap/tree"_s).toByteArray());
    auto *page = new QVBoxLayout(this);
    page->setContentsMargins(0, 0, 0, 0);
    page->addWidget(m_split);

    connect(m_tree->selectionModel(), &QItemSelectionModel::currentChanged, this,
            [this](const QModelIndex &index) { m_requests->setUnder(m_model->url(index)); });
    connect(all, &QPushButton::clicked, this, [this] {
        m_tree->selectionModel()->clear();
        m_requests->setUnder({});
    });
    connect(m_inScope, &QPushButton::toggled, this, [this](bool on) {
        m_model->setInScopeOnly(on);
        remake();
    });
    connect(m_tree, &QTreeView::customContextMenuRequested, this, &SiteMapPage::openMenu);

    // Not for every single request.
    m_refresh->setSingleShot(true);
    m_refresh->setInterval(250);
    connect(m_refresh, &QTimer::timeout, m_model, qOverload<>(&SiteModel::refresh));
    connect(core, &CoreClient::siteChanged, this, [this](bool remade) {
        if (remade)
            remake();
        else if (!m_refresh->isActive())
            m_refresh->start();
    });
    connect(core, &CoreClient::projectChanged, this, [this] {
        m_requests->setUnder({});
        m_model->reset();
    });
}

SiteMapPage::~SiteMapPage()
{
    QSettings().setValue(u"siteMap/tree"_s, m_split->saveState());
}

// Makes the tree anew, and opens and chooses what was open and chosen.
void SiteMapPage::remake()
{
    m_refresh->stop();
    QList<QStringList> open;
    const auto collect = [&](const auto &collect, const QModelIndex &above) -> void {
        for (int row = 0; row < m_model->rowCount(above); ++row) {
            const QModelIndex index = m_model->index(row, 0, above);
            if (!m_tree->isExpanded(index))
                continue;
            open << m_model->names(index);
            collect(collect, index);
        }
    };
    collect(collect, {});
    const QStringList chosen = m_model->names(m_tree->currentIndex());
    {
        const QSignalBlocker quiet(m_tree->selectionModel());
        m_model->reset();
    }
    for (const QStringList &names : std::as_const(open)) {
        if (const QModelIndex index = m_model->find(names); index.isValid())
            m_tree->expand(index);
    }
    if (chosen.isEmpty())
        return;
    if (const QModelIndex index = m_model->find(chosen); index.isValid())
        m_tree->setCurrentIndex(index);
    else
        m_requests->setUnder({});
}

void SiteMapPage::openMenu(const QPoint &place)
{
    const QModelIndex index = m_tree->indexAt(place);
    if (!index.isValid())
        return;
    const QString url = m_model->url(index);
    // A host is only this one, and not also those whose names begin with it.
    const QString start = index.parent().isValid() ? url : url + u'/';
    QMenu menu;
    menu.addAction(tr("Add to scope"), this, [this, start] { m_core->addToScope(start, true); });
    menu.addAction(tr("Exclude from scope"), this, [this, start] { m_core->addToScope(start, false); });
    menu.addSeparator();
    // The tree may be made anew while the menu is open.
    const QPersistentModelIndex kept(index);
    menu.addAction(tr("Expand branch"), this, [this, kept] {
        if (!kept.isValid())
            return;
        m_model->fetchMore(kept);
        // Everything at once could be a hundred thousand rows.
        m_tree->expandRecursively(kept, 3);
    });
    menu.addAction(tr("Collapse branch"), this, [this, kept] { m_tree->collapse(kept); });
    menu.addSeparator();
    menu.addAction(tr("Copy URL"), this, [start] { QGuiApplication::clipboard()->setText(start); });
    menu.exec(m_tree->viewport()->mapToGlobal(place));
}
