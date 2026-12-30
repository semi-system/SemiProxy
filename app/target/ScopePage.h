#pragma once

#include "Types.h"

#include <QWidget>

#include <optional>

class CoreClient;
class QLabel;
class QPushButton;
class QTableWidget;

// The rules that say what the user is working on.
class ScopePage : public QWidget
{
    Q_OBJECT

public:
    explicit ScopePage(CoreClient *core, QWidget *parent = nullptr);

    const QList<ScopeRule> &rules() const { return m_rules; }
    void add(const ScopeRule &rule);
    void remove(int index);
    QString problemText() const;

private:
    void load();
    void store();
    void show();
    // Asks for a rule. Nothing if it was cancelled.
    std::optional<ScopeRule> ask(const ScopeRule &rule);

    CoreClient *m_core;
    QList<ScopeRule> m_rules;
    QTableWidget *m_table;
    QPushButton *m_edit, *m_remove;
    QLabel *m_problem;
    bool m_storing = false;
};
