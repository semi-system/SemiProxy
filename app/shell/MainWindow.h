#pragma once

#include "AppSettings.h"

#include <QMainWindow>

#include <functional>

class BannerBar;
class ComparerPage;
class CoreClient;
class DecoderPage;
class HistoryPage;
class InterceptPage;
class IntruderPage;
class RepeaterPage;
class SiteMapPage;
class QFileDialog;
class QLabel;
class QMenu;
class QTabWidget;

class MainWindow : public QMainWindow
{
    Q_OBJECT

public:
    // Both in the order of Burp, which the hands of many people know.
    enum Tab { Target, Proxy, Intruder, Repeater, Decoder, Comparer };
    enum ProxyTab { Intercept, HttpHistory, WebSocketsHistory, MatchAndReplace };
    // Asks for a file to save to, or else to open. Empty if there is none.
    using FilePicker = std::function<QString(bool save)>;

    // Without a core there is only the frame.
    explicit MainWindow(CoreClient *core = nullptr, QWidget *parent = nullptr);

    // Listens as the settings say, and offers what a crash has left.
    void start();
    void applySettings(const AppSettings &settings);
    void openBrowser();
    void openPath(const QString &path); // a project

    void setProxyPage(ProxyTab tab, QWidget *page);
    void showTab(Tab tab);
    void showProxyTab(ProxyTab tab); // and the tab of the proxy
    QString proxyTabText(ProxyTab tab) const;
    Tab currentTab() const;
    QStringList tabTexts() const;
    BannerBar *banners() const { return m_banners; }
    QFileDialog *makeFileDialog(bool save);
    void setFilePicker(const FilePicker &picker) { m_pickFile = picker; }

protected:
    void closeEvent(QCloseEvent *event) override;

private:
    void makeMenus();
    void makeProjectMenu();
    void makeIntruderMenu();
    void makeRepeaterMenu();
    void markTab(Tab tab, bool isNew); // that something was put there
    void setTabPage(Tab tab, QWidget *page);
    void connectCore();
    void openSettings();
    void showProject();
    void showListeners();
    void offerLeftovers();
    void deleteLeftovers();

    void newProject();
    void openProject();
    void saveAs();
    // Runs it at once, or after the user has decided what happens to a project that is not saved, or never.
    void leaveProject(const std::function<void()> &then);

    CoreClient *m_core;
    HistoryPage *m_history = nullptr;
    SiteMapPage *m_siteMap = nullptr;
    InterceptPage *m_intercept = nullptr;
    RepeaterPage *m_repeater = nullptr;
    IntruderPage *m_intruder = nullptr;
    DecoderPage *m_decoder = nullptr;
    ComparerPage *m_comparer = nullptr;
    AppSettings m_settings;
    FilePicker m_pickFile;
    QTabWidget *m_tabs;
    QTabWidget *m_proxyTabs;
    BannerBar *m_banners;
    QMenu *m_recent = nullptr;
    QLabel *m_listening, *m_project, *m_ai;
    QStringList m_aiCalls; // the newest first
    AiAccess m_aiAccess;   // as it is now
    std::function<void()> m_afterSaving; // what waits until the project is saved
    quint64 m_saving = 0;
    bool m_leaving = false; // everything that had to be asked has been asked
};
