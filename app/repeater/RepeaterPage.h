#pragma once

#include "RequestTabs.h"
#include "Types.h"

class CoreClient;
class RepeaterTab;

class RepeaterPage : public RequestTabs
{
    Q_OBJECT

public:
    explicit RepeaterPage(CoreClient *core, QWidget *parent = nullptr);

    QList<RepeaterTab *> tabs() const;
    void addEmpty() override;
    void saveAll(); // what was typed and is not in the project yet

    const SendOptions &options() const { return m_options; }
    void setOptions(const SendOptions &options); // and remembers them

protected:
    void nameChanged(QWidget *page, const QString &name) override;
    void closed(QWidget *page) override;
    QString whatIsLost(QWidget *page) const override;

private:
    void load();
    void add(const RepeaterRequest &request);

    CoreClient *m_core;
    SendOptions m_options;
};
