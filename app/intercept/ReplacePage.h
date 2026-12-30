#pragma once

#include "Types.h"

#include <QWidget>

#include <optional>

class CoreClient;
class QCheckBox;
class RuleList;

// Match and replace: what is changed in every message on its way.
class ReplacePage : public QWidget
{
    Q_OBJECT

public:
    explicit ReplacePage(CoreClient *core, QWidget *parent = nullptr);

    const QList<ReplaceRule> &rules() const { return m_rules; }
    void add(const ReplaceRule &rule);
    QString problemText() const;

private:
    void load();
    void store();
    void show();
    // Asks for a rule. Nothing if it was cancelled.
    std::optional<ReplaceRule> ask(const ReplaceRule &rule);

    CoreClient *m_core;
    QList<ReplaceRule> m_rules;
    RuleList *m_list;
    QCheckBox *m_inScope;
};
