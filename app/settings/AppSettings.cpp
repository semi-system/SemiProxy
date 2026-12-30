#include "AppSettings.h"

#include <QSettings>

using namespace Qt::StringLiterals;

static const qsizetype RECENT = 8;

AppSettings AppSettings::load()
{
    const QSettings store;
    AppSettings settings;
    settings.listeners = store.value(u"proxy/listeners"_s, settings.listeners).toStringList();
    settings.passthrough = store.value(u"proxy/passthrough"_s).toStringList();
    settings.bodyLimitMb = std::clamp(store.value(u"storage/bodyLimitMb"_s, settings.bodyLimitMb).toInt(), 1, 900);
    settings.browser = store.value(u"browser/path"_s).toString();
    settings.recentProjects = store.value(u"projects/recent"_s).toStringList();
    return settings;
}

void AppSettings::save() const
{
    QSettings store;
    store.setValue(u"proxy/listeners"_s, listeners);
    store.setValue(u"proxy/passthrough"_s, passthrough);
    store.setValue(u"storage/bodyLimitMb"_s, bodyLimitMb);
    store.setValue(u"browser/path"_s, browser);
    store.setValue(u"projects/recent"_s, recentProjects);
}

void AppSettings::addRecent(const QString &path)
{
    recentProjects.removeAll(path);
    recentProjects.prepend(path);
    recentProjects.resize(std::min(recentProjects.size(), RECENT));
}
