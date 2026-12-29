// Which Steam game a window belongs to. Pure, so that it can be tested outside GNOME Shell.

const appId = text => /^[1-9]\d{0,9}$/.test(text ?? '') ? Number(text) : 0;

// `wmClass`: Proton names its windows after the game. `environ`: that of the window's process, as
// in /proc; Steam sets the id for all that it starts. 0: not a game's, as far as can be told.
export function steamGame(wmClass, environ = '') {
    const named = appId(/^steam_app_(\d+)$/i.exec(wmClass ?? '')?.[1]);
    if (named)
        return named;
    const vars = environ.split('\0');
    const value = name => appId(vars.find(v => v.startsWith(`${name}=`))?.slice(name.length + 1));
    return value('SteamAppId') || value('SteamGameId');
}
