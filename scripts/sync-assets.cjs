const fs = require("node:fs")
const path = require("node:path")

/*
 * `npm run assets:sync`: fetches the live Kuro Games Wuwa Tappo catalog (`api/common/activity-config`,
 * `api/common/atlas`, `appearance_asset.json`, `dict/en.json`), adds any new characters, accessories
 * or emotes to assets/catalog.json + asset-manifest.json, and re-downloads any existing PNG whose
 * CDN URL changed.
 *
 * After syncing new or changed character bodies, run:
 *   nix-shell -p 'python3.withPackages(p: [p.pillow p.numpy p.scipy])' pngquant \
 *     --run 'python3 scripts/make-two-hand-bodies.py <changed character ids...>'
 *   nix-shell -p imagemagick pngquant --run 'npm run assets:thumbnails'
 */

const PROJECT_ROOT = path.resolve(__dirname, "..")
const CATALOG_PATH = path.join(PROJECT_ROOT, "assets", "catalog.json")
const MANIFEST_PATH = path.join(PROJECT_ROOT, "asset-manifest.json")

const API_HOST = "https://api-wutheringwaves-wuwatappo.kurogames-global.com"
const FALLBACK_ASSETS_HOSTS = [
	"https://mc-wuwatappo.kurogames-global.com",
	"https://wutheringwaves-wuwatappo.kurogames-global.com",
]
const MANIFEST_HOST = "https://mc-wuwatappo.kurogames-global.com"

const SERIES_LABELS = {
	1001: "Classic",
	1002: "Spinning",
	1003: "ARE",
	1004: "Chubby",
	1005: "Pixel",
	1006: "Miratsu",
}

const EMOTE_LABELS = {
	happy: "Happy",
	effort: "Straining",
	pain: "Pain",
	stunned: "Stunned",
	idle: "Idle",
	angry: "Angry",
	surprised: "Surprise",
	threaten: "Threat",
	triumph: "Smug",
}

const RARITY_SET = new Set(["common", "uncommon", "rare", "epic"])

function slugify(text) {
	return String(text)
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, "-")
		.replace(/^-+|-+$/g, "")
}

async function fetchWithRetry(url, options = {}, attempts = 4) {
	let lastError
	for (let attempt = 1; attempt <= attempts; attempt++) {
		try {
			const response = await fetch(url, {
				...options,
				signal: AbortSignal.timeout(20_000),
			})
			if (!response.ok) throw new Error(`HTTP ${response.status} for ${url}`)
			return response
		} catch (error) {
			lastError = error
			if (attempt < attempts) await new Promise(resolve => setTimeout(resolve, 600 * attempt))
		}
	}
	throw lastError
}

async function fetchJson(url, headers = {}) {
	const response = await fetchWithRetry(url, { headers })
	return response.json()
}

async function fetchFirstJson(urls, headers = {}) {
	let lastError
	for (const url of urls) {
		try {
			return await fetchJson(url, headers)
		} catch (error) {
			lastError = error
		}
	}
	throw lastError
}

async function downloadPng(relativeUrl, destFile, hosts) {
	const cleanRel = String(relativeUrl).replace(/^\/+/, "")
	let lastError
	for (const host of hosts) {
		const url = `${host.replace(/\/+$/, "")}/${cleanRel}`
		try {
			const response = await fetchWithRetry(url, {}, 3)
			const buffer = Buffer.from(await response.arrayBuffer())
			if (buffer.length < 24 || buffer.readUInt32BE(0) !== 0x89504e47)
				throw new Error(`Invalid PNG response from ${url}`)
			fs.mkdirSync(path.dirname(destFile), { recursive: true })
			fs.writeFileSync(destFile, buffer)
			return
		} catch (error) {
			lastError = error
		}
	}
	throw lastError
}

async function runPool(tasks, concurrency = 8) {
	let cursor = 0
	const workers = Array.from({ length: Math.min(concurrency, tasks.length) }, async () => {
		while (cursor < tasks.length) {
			const index = cursor++
			await tasks[index]()
		}
	})
	await Promise.all(workers)
}

function uniqueSlug(base, used) {
	let candidate = base
	for (let suffix = 2; used.has(candidate); suffix++) candidate = `${base}-${suffix}`
	used.add(candidate)
	return candidate
}

async function main() {
	const apiHeaders = {
		Origin: "https://wuwatappo.kurogames-global.com",
		Referer: "https://wuwatappo.kurogames-global.com/",
	}

	console.log("Fetching live Kuro metadata...")
	const activity = await fetchJson(`${API_HOST}/api/common/activity-config`, apiHeaders)
	const atlasReply = await fetchJson(`${API_HOST}/api/common/atlas`, apiHeaders)
	if (!Array.isArray(atlasReply?.data)) throw new Error("Unexpected api/common/atlas shape")

	const primaryHost = activity?.data?.assets_host?.trim()?.replace(/\/+$/, "")
	const hosts = [...new Set([primaryHost, ...FALLBACK_ASSETS_HOSTS].filter(Boolean))]

	const assetHostJson = await fetchFirstJson(hosts.map(h => `${h}/app/json-host/appearance_asset_host.json`))
	const dictHostJson = await fetchFirstJson(hosts.map(h => `${h}/app/json-host/dict_host.json`))
	const appearanceAsset = await fetchJson(assetHostJson.url)
	const dictEn = await fetchJson(dictHostJson.url.en)

	const catalog = JSON.parse(fs.readFileSync(CATALOG_PATH, "utf8"))
	const manifest = JSON.parse(fs.readFileSync(MANIFEST_PATH, "utf8"))

	const atlasById = new Map(atlasReply.data.map(entry => [entry.asset_id, entry]))
	const atlasByHighlight = new Map()
	for (const [atlasKey, baseType] of [
		["character_skin_atlas", "character_skin"],
		["accessory_atlas", "accessory"],
		["emote_atlas", "emote"],
	]) {
		for (const [atlasIdStr, entry] of Object.entries(appearanceAsset[atlasKey] || {})) {
			atlasByHighlight.set(`${baseType}:${entry.height_light_id}`, {
				atlasId: Number(atlasIdStr),
				atlasUrl: entry.url,
				meta: atlasById.get(Number(atlasIdStr)),
			})
		}
	}

	const catalogByKey = new Map(catalog.items.map(item => [`${item.type}:${item.assetId}`, item]))
	const usedSlugs = {
		character: new Set(catalog.items.filter(i => i.type === "character").map(i => i.image.split("/")[2])),
		accessory: new Set(catalog.items.filter(i => i.type === "accessory").map(i => i.image.split("/")[2])),
		emote: new Set(catalog.items.filter(i => i.type === "emote").map(i => i.image.split("/")[2])),
	}

	const downloads = []
	const addedItems = []
	const bodyChangedCharacters = new Set()
	let updatedFiles = 0

	function queueFile(relAssetPath, remoteRelUrl, isCharacterBody = false, characterId = null) {
		if (!remoteRelUrl) return
		const manifestKey = relAssetPath.replace(/^assets\//, "")
		const manifestUrl = `${MANIFEST_HOST}/${remoteRelUrl.replace(/^\/+/, "")}`
		const destFile = path.join(PROJECT_ROOT, relAssetPath)
		const needsDownload = manifest[manifestKey] !== manifestUrl || !fs.existsSync(destFile)
		if (!needsDownload) return
		downloads.push(async () => {
			await downloadPng(remoteRelUrl, destFile, hosts)
			manifest[manifestKey] = manifestUrl
			updatedFiles++
			if (isCharacterBody && characterId) bodyChangedCharacters.add(characterId)
		})
	}

	// 1. Sync existing items (re-download updated PNGs & sync offsets/rarity)
	const apiTypeFor = { character: "character_skin", accessory: "accessory", emote: "emote" }
	for (const item of catalog.items) {
		const apiType = apiTypeFor[item.type]
		const entry = appearanceAsset[apiType]?.[String(item.assetId)]
		if (!entry) continue
		const atlasInfo = atlasByHighlight.get(`${apiType}:${item.assetId}`)

		item.offsetX = Number(entry.offset_x) || 0
		item.offsetY = Number(entry.offset_y) || 0
		item.myX = Number(entry.my_offset_x) || 0
		item.myY = Number(entry.my_offset_y) || 0
		const rarity = atlasInfo?.meta?.rarity?.toLowerCase()
		if (rarity && RARITY_SET.has(rarity)) item.rarity = rarity

		queueFile(item.image, entry.url)
		queueFile(item.thumbnail, atlasInfo?.atlasUrl)
		if (item.type === "character" && item.layers) {
			for (const layer of ["body1", "body2", "body3", "head1", "head2"]) {
				queueFile(item.layers[layer], entry[layer]?.url, layer.startsWith("body"), item.id)
			}
		}
	}

	// 2. Add missing characters, accessories, emotes
	const newCharacters = []
	const newAccessories = []
	const newEmotes = []

	for (const [idStr, entry] of Object.entries(appearanceAsset.character_skin || {})) {
		const assetId = Number(idStr)
		if (catalogByKey.has(`character:${assetId}`)) continue
		const atlasInfo = atlasByHighlight.get(`character_skin:${assetId}`)
		const meta = atlasInfo?.meta || {}
		const roleId = Number(entry.game_role_id) || 0
		const code = String(meta.asset_code || "")
		const roleName = catalog.filters.roles[String(roleId)] || dictEn.character?.[String(roleId)] || `Role ${roleId}`
		if (roleId > 0 && !catalog.filters.roles[String(roleId)]) {
			catalog.filters.roles[String(roleId)] = roleName
		}

		let name
		let baseSlug
		if (code === "1007" && meta.asset_name && dictEn.character?.[meta.asset_name]) {
			name = dictEn.character[meta.asset_name]
			baseSlug = slugify(name)
		} else {
			const seriesLabel = SERIES_LABELS[code] || dictEn.series?.[code] || code || "Skin"
			name = `${roleName} · ${seriesLabel}`
			baseSlug = slugify(`${roleName}-${seriesLabel}`)
		}
		const slug = uniqueSlug(baseSlug || `character-${assetId}`, usedSlugs.character)
		const baseDir = `assets/characters/${slug}`
		const rarity = (meta.rarity || "common").toLowerCase()
		const item = {
			id: `character:${assetId}`,
			type: "character",
			assetId,
			roleId,
			code,
			name,
			rarity: RARITY_SET.has(rarity) ? rarity : "common",
			image: `${baseDir}/portrait.png`,
			thumbnail: `${baseDir}/thumbnail.png`,
			offsetX: Number(entry.offset_x) || 0,
			offsetY: Number(entry.offset_y) || 0,
			myX: Number(entry.my_offset_x) || 0,
			myY: Number(entry.my_offset_y) || 0,
			layers: {
				body1: `${baseDir}/body1.png`,
				body2: `${baseDir}/body2.png`,
				body3: `${baseDir}/body3.png`,
				body4: `${baseDir}/body4.png`,
				head1: `${baseDir}/head1.png`,
				head2: `${baseDir}/head2.png`,
			},
			starter: false,
			roleName,
		}
		newCharacters.push(item)
		addedItems.push(item)
		queueFile(item.image, entry.url)
		queueFile(item.thumbnail, atlasInfo?.atlasUrl)
		for (const layer of ["body1", "body2", "body3", "head1", "head2"]) {
			queueFile(item.layers[layer], entry[layer]?.url, layer.startsWith("body"), item.id)
		}
	}

	for (const [idStr, entry] of Object.entries(appearanceAsset.accessory || {})) {
		const assetId = Number(idStr)
		if (catalogByKey.has(`accessory:${assetId}`)) continue
		const atlasInfo = atlasByHighlight.get(`accessory:${assetId}`)
		const meta = atlasInfo?.meta || {}
		const code = String(meta.asset_code || "")
		const name = dictEn.accessory?.[code] || meta.asset_name?.replace(/\.png$/i, "") || `Accessory ${assetId}`
		const slug = uniqueSlug(slugify(name) || `accessory-${assetId}`, usedSlugs.accessory)
		const baseDir = `assets/accessories/${slug}`
		const rarity = (meta.rarity || "common").toLowerCase()
		const item = {
			id: `accessory:${assetId}`,
			type: "accessory",
			assetId,
			roleId: Number(entry.game_role_id) || 0,
			code,
			name,
			rarity: RARITY_SET.has(rarity) ? rarity : "common",
			image: `${baseDir}/image.png`,
			thumbnail: `${baseDir}/thumbnail.png`,
			offsetX: Number(entry.offset_x) || 0,
			offsetY: Number(entry.offset_y) || 0,
			myX: Number(entry.my_offset_x) || 0,
			myY: Number(entry.my_offset_y) || 0,
			layers: {},
			starter: false,
			roleName: "",
		}
		newAccessories.push(item)
		addedItems.push(item)
		queueFile(item.image, entry.url)
		queueFile(item.thumbnail, atlasInfo?.atlasUrl)
	}

	for (const [idStr, entry] of Object.entries(appearanceAsset.emote || {})) {
		const assetId = Number(idStr)
		if (catalogByKey.has(`emote:${assetId}`)) continue
		const atlasInfo = atlasByHighlight.get(`emote:${assetId}`)
		const meta = atlasInfo?.meta || {}
		const roleId = Number(entry.game_role_id) || 0
		const roleName =
			roleId === 0
				? "Abby"
				: catalog.filters.roles[String(roleId)] || dictEn.character?.[String(roleId)] || `Role ${roleId}`
		if (roleId > 0 && !catalog.filters.roles[String(roleId)]) {
			catalog.filters.roles[String(roleId)] = roleName
		}
		const match = String(meta.asset_name || "").match(/^emote_(?:\d+_)?([a-z0-9]+)\.png$/i)
		const rawKey = match ? match[1].toLowerCase() : String(assetId)
		const emoteLabel = EMOTE_LABELS[rawKey] || dictEn.emote?.[rawKey] || rawKey
		const name = `${roleName} · ${emoteLabel}`
		const slug = uniqueSlug(slugify(`${roleName}-${emoteLabel}`) || `emote-${assetId}`, usedSlugs.emote)
		const baseDir = `assets/emotes/${slug}`
		const rarity = (meta.rarity || "common").toLowerCase()
		const item = {
			id: `emote:${assetId}`,
			type: "emote",
			assetId,
			roleId,
			code: roleId > 0 ? String(roleId) : String(meta.asset_code || ""),
			name,
			rarity: RARITY_SET.has(rarity) ? rarity : "common",
			image: `${baseDir}/image.png`,
			thumbnail: `${baseDir}/thumbnail.png`,
			offsetX: Number(entry.offset_x) || 0,
			offsetY: Number(entry.offset_y) || 0,
			myX: Number(entry.my_offset_x) || 0,
			myY: Number(entry.my_offset_y) || 0,
			layers: {},
			starter: false,
			roleName,
		}
		newEmotes.push(item)
		addedItems.push(item)
		queueFile(item.image, entry.url)
		queueFile(item.thumbnail, atlasInfo?.atlasUrl)
	}

	// Keep catalog grouped by type: character, accessory, emote (sorted by assetId for newly added items)
	const byId = (a, b) => a.assetId - b.assetId
	newCharacters.sort(byId)
	newAccessories.sort(byId)
	newEmotes.sort(byId)

	const existingCharacters = catalog.items.filter(i => i.type === "character")
	const existingAccessories = catalog.items.filter(i => i.type === "accessory")
	const existingEmotes = catalog.items.filter(i => i.type === "emote")
	catalog.items = [
		...existingCharacters,
		...newCharacters,
		...existingAccessories,
		...newAccessories,
		...existingEmotes,
		...newEmotes,
	]

	console.log(
		`Queued ${downloads.length} PNG downloads (${addedItems.length} new items: ${newCharacters.length} characters, ${newAccessories.length} accessories, ${newEmotes.length} emotes).`,
	)
	await runPool(downloads, 8)

	if (addedItems.length > 0 || updatedFiles > 0) {
		catalog.date = new Date().toISOString().slice(0, 10)
		fs.writeFileSync(CATALOG_PATH, JSON.stringify(catalog, null, 2) + "\n", "utf8")
		fs.writeFileSync(MANIFEST_PATH, JSON.stringify(manifest, null, 2) + "\n", "utf8")
	}

	console.log(`Synced ${updatedFiles} PNG files. Total catalog items: ${catalog.items.length}.`)
	if (bodyChangedCharacters.size > 0) {
		console.log("Characters needing body4.png:", [...bodyChangedCharacters].join(" "))
	}
}

main().catch(error => {
	console.error(error)
	process.exit(1)
})
