import assert from 'node:assert/strict';
import {test} from 'node:test';
import {steamGame} from '../halcyon@halcyon.local/steamGames.js';

test('a window is known by its class, else by the environment of its process', () => {
    assert.equal(steamGame('steam_app_438100'), 438100);
    assert.equal(steamGame('steam_app_438100', 'SteamAppId=5\0'), 438100);
    assert.equal(steamGame('Example', 'HOME=/x\0SteamAppId=42\0SteamGameId=43\0'), 42);
    assert.equal(steamGame(null, 'SteamGameId=43'), 43);
});

test('other windows belong to no game', () => {
    assert.equal(steamGame('steam', 'HOME=/x\0NotSteamAppId=42\0'), 0);
    assert.equal(steamGame('steam_app_', ''), 0);
    // Steam sets 0 for itself, and a shortcut to another program has a longer id.
    assert.equal(steamGame('steam_app_0', 'SteamAppId=0\0SteamGameId=12345678901234567890\0'), 0);
    assert.equal(steamGame(null, undefined), 0);
});
