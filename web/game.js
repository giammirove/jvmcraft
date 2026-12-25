// The files of Minecraft: the player shows the folder of their launcher once, and the browser keeps what the game needs. Nothing
// of Minecraft is part of the page, and nothing is sent anywhere.
'use strict';

const VERSION = '26.4.1';
const GAME = 'jvmcraft-game'; // the cache that service.js answers from
const SAVED = 'jvmcraft'; // the folder for worlds and settings, in the browser's storage

// What the game starts with.
const GAME_OPTIONS = `version:5141
graphicsPreset:"custom"
onboardAccessibility:false
renderDistance:4
simulationDistance:5
biomeBlendRadius:0
mipmapLevels:2
cloudStatus:"false"
particles:1
entityShadows:false
menuBackgroundBlurriness:0
`;

/// The library's place in the folder `libraries`.
function pathOf(name) {
  const [group, artifact, version, classifier] = name.split(':');
  return `${group.replaceAll('.', '/')}/${artifact}/${version}/${artifact}-${version}${classifier ? '-' + classifier : ''}.jar`;
}

/// The files that the game needs, [path in the page, file], and the arguments of java, without an account.
/// `files`: those of the launcher, by their paths.
async function minecraft(files) {
  const json = async (path) => JSON.parse(await need(path).text());
  const need = (path) => {
    const file = files.get(base + path);
    if (!file) throw new Error(`${path} is missing. Start Minecraft ${VERSION} once with the launcher.`);
    return file;
  };
  // Of Prism Launcher and MultiMC, or of the one from Mojang. The player may have chosen a folder above it.
  const ofPrism = `meta/net.minecraft/${VERSION}.json`, ofMojang = `versions/${VERSION}/${VERSION}.json`;
  const found = [...files.keys()].find((path) => path.endsWith(ofPrism) || path.endsWith(ofMojang));
  if (!found) throw new Error(`Minecraft ${VERSION} isn't in this folder.`);
  const isPrism = found.endsWith(ofPrism), base = found.slice(0, -(isPrism ? ofPrism : ofMojang).length);

  const game = await json(isPrism ? ofPrism : ofMojang);
  let libraries = game.libraries;
  if (isPrism) {
    const lwjgl = game.requires.find((other) => other.uid === 'org.lwjgl3').suggests;
    libraries = [...(await json(`meta/org.lwjgl3/${lwjgl}.json`)).libraries, ...libraries, game.mainJar];
  }
  const kept = [], classPath = [];
  const add = (path, from) => { kept.push([path, need(from)]); classPath.push(path); };
  for (const { name, rules } of libraries) {
    const systems = (rules ?? []).filter((rule) => rule.action === 'allow').map((rule) => rule.os?.name);
    // Native code of a computer is of no use here.
    if ((systems.length && !systems.includes(undefined)) || name.includes('natives')) continue;
    add('/libraries/' + pathOf(name), 'libraries/' + pathOf(name));
  }
  if (!isPrism) add('/client.jar', `versions/${VERSION}/${VERSION}.jar`);

  const index = `assets/indexes/${game.assetIndex.id}.json`;
  kept.push(['/' + index, need(index)]);
  for (const hash of new Set(Object.values((await json(index)).objects).map((object) => object.hash))) {
    const path = `assets/objects/${hash.slice(0, 2)}/${hash}`;
    if (files.has(base + path)) kept.push(['/' + path, need(path)]);
  }

  const directory = '/saved/' + SAVED;
  const values = { auth_player_name: 'Player', version_name: VERSION, game_directory: directory, assets_root: '/assets', assets_index_name: game.assetIndex.id,
    auth_uuid: '0'.repeat(32), auth_access_token: '0', user_type: 'legacy', version_type: 'release' };
  const given = isPrism ? game.minecraftArguments.split(' ') : game.arguments.game.filter((argument) => typeof argument === 'string');
  const options = ['-Xmx1g',
    // The image of the class library isn't mapped, as a mapping would fetch all of it.
    '-Djdk.image.use.jvm.map=false', '-Djdk.image.map.all=false',
    // The page has poll, but not epoll.
    '-Djava.nio.channels.spi.SelectorProvider=sun.nio.ch.PollSelectorProvider',
    '-Djava.library.path=/natives', '-Dorg.lwjgl.librarypath=/natives', '-Djna.boot.library.path=/natives', '-Djna.nounpack=true',
    '-Dorg.lwjgl.util.NoFunctionChecks=true', '-Dorg.lwjgl.util.NoHashChecks=true', '-Dorg.lwjgl.system.allocator=system'];
  return { kept, launch: { version: VERSION, directory, arguments: [...options, '-cp', classPath.join(':'), game.mainClass,
    ...given.map((argument) => argument.replace(/\$\{(\w+)\}/g, (_, name) => values[name] ?? '0'))] } };
}

/// How to start the game, if its files are here.
async function installed() {
  const launch = await (await (await caches.open(GAME)).match('game/launch.json'))?.json();
  return launch?.version === VERSION ? launch : null;
}

async function install(files, progress) {
  const { kept, launch } = await minecraft(files);
  // The browser shouldn't drop them, or the worlds, when it needs room. Firefox asks the player, who may not see it at once.
  navigator.storage.persist?.();
  await caches.delete(GAME);
  const cache = await caches.open(GAME), lines = [];
  let next = 0, done = 0;
  const all = kept.reduce((sum, [, file]) => sum + file.size, 0);
  const store = async () => {
    while (next < kept.length) {
      const number = next++, [path, file] = kept[number];
      if (file.size) lines.push(`P game/${number} ${file.size} ${file.size}`);
      lines.push(`F 0 ${file.size} ${path}`);
      await cache.put(`game/${number}/0`, new Response(file));
      progress((done += file.size) / all);
    }
  };
  await Promise.all(Array.from({ length: 16 }, store));
  await cache.put('game/files', new Response(lines.join('\n')));
  await makeOptions();
  // Last: with it they are complete.
  await cache.put('game/launch.json', Response.json(launch));
}

async function makeOptions() {
  const directory = await (await navigator.storage.getDirectory()).getDirectoryHandle(SAVED, { create: true });
  if (await directory.getFileHandle('options.txt').catch(() => null)) return;
  const file = await (await directory.getFileHandle('options.txt', { create: true })).createWritable();
  await file.write(GAME_OPTIONS);
  await file.close();
}

/// Of the versions of the class library, only the one that this page has.
async function removeOldLibraries() {
  const current = 'jvmcraft-' + (await (await fetch('files')).text()).match(/library-\w+/)[0];
  for (const name of await caches.keys()) if (name.startsWith('jvmcraft-library-') && name !== current) await caches.delete(name);
}
