/*
 * Public facade for the studio's online session.
 * Split across:
 *   - client.ts: transport, account state, bag/preset/chest-clock sync
 *   - room.ts:   multiplayer room state, socket events, outfit sync
 *   - login.ts:  Kuro browser login flow, UID login, logout/renew
 *   - sync.ts:   chests, redeem codes, presets, favorites, synthesis
 */

export {
	bagNotice,
	balance,
	busy,
	chestClock,
	chestClockAt,
	errorCode,
	loggedIn,
	pendingClicks,
	refreshChestClock,
	spentClicks,
	user,
} from "./client"

export {
	cancelBrowserLogin,
	chooseRole,
	codeCooldownEnd,
	login,
	loginError,
	loginRoles,
	loginStage,
	loginSwitching,
	logout,
	refreshAccount,
	refreshStatus,
	renewSession,
	sendCode,
	startBrowserLogin,
	switchCharacter,
} from "./login"

export {
	createRoom,
	joinRoom,
	leaveRoom,
	memberAction,
	randomJoinRoom,
	room,
	roomLink,
	roomMembers,
	roomNotice,
	setRoomPublic,
	showMember,
} from "./room"

export {
	createPreset,
	deletePreset,
	listPresets,
	openChest,
	redeem,
	saveAppearance,
	setFavorite,
	syncCreatePreset,
	syncDeletePreset,
	syncFavorite,
	syncUpdatePreset,
	synthesize,
	updatePreset,
} from "./sync"
