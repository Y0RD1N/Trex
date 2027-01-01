/**
 * Lo que el motor usa de Tauri. Los comandos y los eventos van al guion en marcha (`guion.mjs`); lo que
 * necesita una ventana no existe aquí.
 */
export const invoke = (command, args) => globalThis.host.invoke(command, args);
export const listen = (name, callback) => globalThis.host.listen(name, callback);
export const emit = () => Promise.resolve();
export const isTauri = () => true;
export const convertFileSrc = path => path;
export class Channel {}

const windowOnly = () => { throw new Error("No disponible sin ventana."); };
export const open = windowOnly, save = windowOnly, ask = windowOnly, message = windowOnly, confirm = windowOnly;
export const openUrl = windowOnly, openPath = windowOnly, revealItemInDir = windowOnly;
export const isPermissionGranted = windowOnly, requestPermission = windowOnly, sendNotification = windowOnly;
export const getCurrentWindow = windowOnly, getCurrentWebview = windowOnly;
