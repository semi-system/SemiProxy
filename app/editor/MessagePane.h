#pragma once

#include "Types.h"

#include <QWidget>

class HexView;
class MessageEditor;
class QButtonGroup;
class QHBoxLayout;
class QLabel;
class QLineEdit;
class QMenu;
class QPushButton;
class QStackedWidget;

// A request or a response with its views and a place to search. As an editor it shows the bytes as they are, because changing the
// space between them would change what is sent.
class MessagePane : public QWidget
{
    Q_OBJECT

public:
    enum Use { Viewer, Editor };
    enum View { Pretty, Raw, Hex };

    explicit MessagePane(const QString &title, Use use = Viewer, QWidget *parent = nullptr);

    // The same one, maybe with more of it, stays where it is being read.
    enum Which { AnotherMessage, SameMessage };
    void setMessage(const MessageView &message, Which which = AnotherMessage);
    void clear();
    // What is in the editor now.
    QByteArray bytes() const;

    void setView(View view);
    QString noteText() const;
    MessageEditor *editor() const { return m_editor; }

    // Whether there are buttons to choose between the message as it came and as it was passed on.
    void setVersions(bool there, bool editedShown = true);
    bool hasVersions() const;

signals:
    void changed(); // by the user
    void versionChosen(bool edited);
    // Before the menu of the editor opens. What is added comes first in it.
    void menuWanted(QMenu *menu);

private:
    void refresh(bool keepPlace = false);
    void search(bool forward);
    void openSearch();
    void openMenu(const QPoint &place);
    void convert(Codec codec, bool encode);

    Use m_use;
    MessageView m_message;
    View m_view;
    MessageEditor *m_editor;
    HexView *m_hex;
    QStackedWidget *m_stack;
    QButtonGroup *m_buttons, *m_versionButtons;
    QPushButton *m_original, *m_edited;
    QLabel *m_note;
    QWidget *m_searchBar;
    QLineEdit *m_searchText;
};
