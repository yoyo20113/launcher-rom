const { contextBridge, ipcRenderer, webUtils } = require('electron');

contextBridge.exposeInMainWorld('api', {
  init: () => ipcRenderer.invoke('app:init'),
  saveConfig: (partial) => ipcRenderer.invoke('config:save', partial),
  scan: () => ipcRenderer.invoke('library:scan'),
  exists: (paths) => ipcRenderer.invoke('fs:exists', paths),
  pickFolder: (title) => ipcRenderer.invoke('dialog:folder', title),
  pickExe: () => ipcRenderer.invoke('dialog:exe'),
  detectEmulators: (folder) => ipcRenderer.invoke('emulators:detect', folder),
  catalog: () => ipcRenderer.invoke('catalog:list'),
  checkUpdates: (force) => ipcRenderer.invoke('catalog:check', force),
  install: (id) => ipcRenderer.invoke('catalog:install', id),
  onInstallProgress: (cb) => ipcRenderer.on('install:progress', (_e, p) => cb(p)),
  openEmulator: (id) => ipcRenderer.invoke('emulators:open', id),
  decryptInfo: () => ipcRenderer.invoke('decrypt:info'),
  pickRom3ds: () => ipcRenderer.invoke('dialog:rom3ds'),
  pickKeys: () => ipcRenderer.invoke('dialog:keys'),
  decrypt: (input, folder) => ipcRenderer.invoke('decrypt:run', { input, folder }),
  onDecryptProgress: (cb) => ipcRenderer.on('decrypt:progress', (_e, p) => cb(p)),
  pathForFile: (file) => webUtils.getPathForFile(file),
  newEmulator: () => ipcRenderer.invoke('emulators:new'),
  launch: (game, emulatorId, remember) => ipcRenderer.invoke('game:launch', { game, emulatorId, remember }),
});
