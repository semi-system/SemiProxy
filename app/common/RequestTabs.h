#pragma once

#include <QWidget>

class QStackedWidget;
class QTabWidget;

// Requests in tabs that can be named and closed, and something to begin with while there are none.
class RequestTabs : public QWidget
{
    Q_OBJECT

public:
    RequestTabs(const QString &emptyText, const QString &addText, QWidget *parent = nullptr);

    QStringList names() const;
    int count() const;
    void rename(int index, const QString &name);
    void close(int index);
    virtual void addEmpty() = 0;

protected:
    void addPage(QWidget *page, const QString &name);
    QWidget *page(int index) const;
    void showLast();
    void removeAll(); // without telling anybody

    virtual void nameChanged(QWidget *page, const QString &name) = 0;
    virtual void closed(QWidget *page) = 0; // before it is deleted
    // What cannot be brought back once it is closed, to ask before. Nothing if there is no need to.
    virtual QString whatIsLost(QWidget *) const { return {}; }

private:
    void askForName(int index);
    void showPages();

    QStackedWidget *m_stack;
    QTabWidget *m_tabs;
};
