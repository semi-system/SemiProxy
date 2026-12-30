#pragma once

#include "Types.h"

#include <QWidget>

class CoreClient;
class QStackedWidget;
class QTabWidget;
class RepeaterTab;

class RepeaterPage : public QWidget
{
    Q_OBJECT

public:
    explicit RepeaterPage(CoreClient *core, QWidget *parent = nullptr);

    QList<RepeaterTab *> tabs() const;
    QStringList names() const;
    void addEmpty();
    void rename(int index, const QString &name);
    void close(int index);
    void saveAll(); // what was typed and is not in the project yet

    const SendOptions &options() const { return m_options; }
    void setOptions(const SendOptions &options); // and remembers them

private:
    void load();
    void add(const RepeaterRequest &request);
    void showTabs();
    void askForName(int index);

    CoreClient *m_core;
    QStackedWidget *m_stack;
    QTabWidget *m_tabs;
    SendOptions m_options;
};
