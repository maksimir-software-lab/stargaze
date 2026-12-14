export const APP_VERSION = import.meta.env.VITE_RELEASE_VERSION ?? "";
export const MINIMUM_MACOS_VERSION = "13";
export const IS_DOWNLOAD_AVAILABLE = /^\d+\.\d+\.\d+$/.test(APP_VERSION);
export const DOWNLOAD_URL = `https://stargaze.maksimir.dev/downloads/Stargaze-${APP_VERSION}.dmg`;
