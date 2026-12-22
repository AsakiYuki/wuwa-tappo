import type { CatalogItem } from "./types"

/** The game's images, which the user downloaded; the app serves them from disk (src-tauri/src/app/assets.rs). */
const GAME_IMAGES = /Windows/.test(navigator.userAgent) ? "http://wuwa-asset.localhost" : "wuwa-asset://localhost"

/** Paths are relative to the app root; renderer pages live one level below it. */
export function assetPath(file: string | undefined): string {
	if (!file) return ""
	if (/^assets\/(characters|accessories|emotes)\//.test(file)) return file.replace("assets", GAME_IMAGES)
	return file.startsWith("assets/") ? `../${file}` : file
}

export function itemName(item?: Pick<CatalogItem, "name"> | null): string {
	return item?.name ?? ""
}

export const isMac =
	window.petAPI?.platform === "darwin" ||
	/Mac|iPhone|iPod|iPad/.test(navigator.platform) ||
	/Macintosh|Mac OS X/.test(navigator.userAgent)
