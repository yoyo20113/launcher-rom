// Liste des consoles reconnues.
//  - ext     : extensions qui identifient la console SANS ambiguïté
//  - shared  : extensions partagées avec d'autres consoles (.iso, .chd, .zip...)
//              -> la console est alors déduite du nom du dossier (aliases)
//  - aliases : noms de dossiers qui désignent cette console
const SYSTEMS = [
  { id: 'nes',        name: 'NES',                 color: '#c0392b', ext: ['.nes', '.fds', '.unf'],        shared: ['.zip', '.7z'],         aliases: ['nes', 'famicom', 'nintendo'] },
  { id: 'snes',       name: 'Super Nintendo',      color: '#6c5ce7', ext: ['.sfc', '.smc'],                shared: ['.zip', '.7z'],         aliases: ['snes', 'super nintendo', 'super famicom', 'sfc'] },
  { id: 'n64',        name: 'Nintendo 64',         color: '#27ae60', ext: ['.n64', '.z64', '.v64'],        shared: ['.zip', '.7z'],         aliases: ['n64', 'nintendo 64', 'nintendo64'] },
  { id: 'gb',         name: 'Game Boy',            color: '#7f8c8d', ext: ['.gb'],                         shared: ['.zip', '.7z'],         aliases: ['gb', 'game boy', 'gameboy'] },
  { id: 'gbc',        name: 'Game Boy Color',      color: '#16a085', ext: ['.gbc'],                        shared: ['.zip', '.7z'],         aliases: ['gbc', 'game boy color', 'gameboy color'] },
  { id: 'gba',        name: 'Game Boy Advance',    color: '#8e44ad', ext: ['.gba'],                        shared: ['.zip', '.7z'],         aliases: ['gba', 'game boy advance', 'gameboy advance'] },
  { id: 'nds',        name: 'Nintendo DS',         color: '#95a5a6', ext: ['.nds'],                        shared: ['.zip', '.7z'],         aliases: ['nds', 'ds', 'nintendo ds'] },
  { id: '3ds',        name: 'Nintendo 3DS',        color: '#e74c3c', ext: ['.3ds', '.cci', '.cia', '.3dsx', '.cxi'], shared: [],            aliases: ['3ds', 'nintendo 3ds'] },
  { id: 'gamecube',   name: 'GameCube',            color: '#5b4b9e', ext: ['.gcm', '.gcz'],                shared: ['.iso', '.rvz', '.ciso'], aliases: ['gamecube', 'gc', 'ngc', 'game cube'] },
  { id: 'wii',        name: 'Wii',                 color: '#3498db', ext: ['.wbfs', '.wad'],               shared: ['.iso', '.rvz', '.ciso'], aliases: ['wii'] },
  { id: 'wiiu',       name: 'Wii U',               color: '#0097a7', ext: ['.wua', '.wux', '.wud', '.rpx'], shared: [],                     aliases: ['wiiu', 'wii u'] },
  { id: 'switch',     name: 'Nintendo Switch',     color: '#e60012', ext: ['.nsp', '.xci', '.nsz', '.xcz'], shared: [],                     aliases: ['switch', 'nintendo switch', 'nx'] },
  { id: 'ps1',        name: 'PlayStation',         color: '#636e72', ext: ['.pbp', '.cue', '.ecm'],        shared: ['.chd', '.bin', '.iso', '.m3u', '.img'], aliases: ['ps1', 'psx', 'playstation', 'playstation 1', 'ps one'] },
  { id: 'ps2',        name: 'PlayStation 2',       color: '#2d3436', ext: [],                              shared: ['.iso', '.chd', '.cso', '.bin', '.gz'], aliases: ['ps2', 'playstation 2', 'playstation2'] },
  { id: 'psp',        name: 'PSP',                 color: '#34495e', ext: [],                              shared: ['.iso', '.cso', '.chd', '.pbp'], aliases: ['psp', 'playstation portable'] },
  { id: 'megadrive',  name: 'Mega Drive',          color: '#1e272e', ext: ['.md', '.gen', '.smd'],         shared: ['.zip', '.7z', '.bin'], aliases: ['megadrive', 'mega drive', 'genesis', 'md'] },
  { id: 'mastersystem', name: 'Master System',     color: '#d63031', ext: ['.sms'],                        shared: ['.zip', '.7z'],         aliases: ['mastersystem', 'master system', 'sms'] },
  { id: 'gamegear',   name: 'Game Gear',           color: '#2c3e50', ext: ['.gg'],                         shared: ['.zip', '.7z'],         aliases: ['gamegear', 'game gear', 'gg'] },
  { id: 'dreamcast',  name: 'Dreamcast',           color: '#e67e22', ext: ['.gdi', '.cdi'],                shared: ['.chd'],                aliases: ['dreamcast', 'dc'] },
  { id: 'arcade',     name: 'Arcade',              color: '#f39c12', ext: [],                              shared: ['.zip', '.7z'],         aliases: ['arcade', 'mame', 'fbneo', 'neogeo', 'neo geo', 'cps1', 'cps2', 'cps3'] },
];

const byId = Object.fromEntries(SYSTEMS.map((s) => [s.id, s]));

module.exports = { SYSTEMS, byId };
