#pragma once

#include <QMainWindow>

class CoreClient;
class HistoryPage;
class QTabWidget;

class MainWindow : public QMainWindow
{
    Q_OBJECT

public:
    // Both in the order of Burp, which the hands of many people know.
    enum Tab { Target, Proxy, Intruder, Repeater, Decoder, Comparer };
    enum ProxyTab { Intercept, HttpHistory, WebSocketsHistory, MatchAndReplace };

    // Without a core there is only the frame.
    explicit MainWindow(CoreClient *core = nullptr, QWidget *parent = nullptr);

    void setProxyPage(ProxyTab tab, QWidget *page);
    void showTab(Tab tab);
    Tab currentTab() const;
    QStringList tabTexts() const;

private:
    void makeMenus();

    CoreClient *m_core;
    HistoryPage *m_history = nullptr;
    QTabWidget *m_tabs;
    QTabWidget *m_proxyTabs;
};
