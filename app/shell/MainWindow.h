#pragma once

#include <QMainWindow>

class QTabWidget;

class MainWindow : public QMainWindow
{
    Q_OBJECT

public:
    // Both in the order of Burp, which the hands of many people know.
    enum Tab { Target, Proxy, Intruder, Repeater, Decoder, Comparer };
    enum ProxyTab { Intercept, HttpHistory, WebSocketsHistory, MatchAndReplace };

    explicit MainWindow(QWidget *parent = nullptr);

    void setProxyPage(ProxyTab tab, QWidget *page);
    void showTab(Tab tab);
    Tab currentTab() const;
    QStringList tabTexts() const;

private:
    void makeMenus();

    QTabWidget *m_tabs;
    QTabWidget *m_proxyTabs;
};
