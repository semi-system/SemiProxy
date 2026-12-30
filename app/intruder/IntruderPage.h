#pragma once

#include "RequestTabs.h"
#include "Types.h"

#include <QPointer>

class AttackWindow;
class CoreClient;
class IntruderTab;

class IntruderPage : public RequestTabs
{
    Q_OBJECT

public:
    explicit IntruderPage(CoreClient *core, QWidget *parent = nullptr);
    ~IntruderPage() override;

    QList<IntruderTab *> tabs() const;
    void addEmpty() override;
    void saveAll();
    // The results of an attack, in a window of their own.
    AttackWindow *showAttack(quint64 id);
    QList<AttackWindow *> windows() const;
    void closeWindows(); // without a question
    void deleteAttack(quint64 id); // and its window

protected:
    void nameChanged(QWidget *page, const QString &name) override;
    void closed(QWidget *page) override;

private:
    void load();
    void add(const IntruderRequest &request);

    CoreClient *m_core;
    QList<QPointer<AttackWindow>> m_windows;
};
