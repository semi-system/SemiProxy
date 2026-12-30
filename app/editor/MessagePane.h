#pragma once

#include "Types.h"

#include <QWidget>

class HexView;
class MessageEditor;
class QButtonGroup;
class QLabel;
class QLineEdit;
class QStackedWidget;

// A request or a response with its three views and a place to search.
class MessagePane : public QWidget
{
    Q_OBJECT

public:
    enum View { Pretty, Raw, Hex };

    explicit MessagePane(const QString &title, QWidget *parent = nullptr);

    // The same one, maybe with more of it, stays where it is being read.
    enum Which { AnotherMessage, SameMessage };
    void setMessage(const MessageView &message, Which which = AnotherMessage);
    void clear();
    void setView(View view);
    QString noteText() const;
    MessageEditor *editor() const { return m_editor; }

private:
    void refresh(bool keepPlace = false);
    void search(bool forward);

    MessageView m_message;
    View m_view = Pretty;
    MessageEditor *m_editor;
    HexView *m_hex;
    QStackedWidget *m_stack;
    QButtonGroup *m_buttons;
    QLabel *m_note;
    QWidget *m_searchBar;
    QLineEdit *m_searchText;
};
