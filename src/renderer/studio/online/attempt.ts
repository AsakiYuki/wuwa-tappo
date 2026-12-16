import { toast } from "../toast"

/** Runs a user action and shows its error as a toast; returns whether it succeeded. */
export async function attempt(action: () => unknown, success?: string): Promise<boolean> {
	try {
		await action()
		if (success) toast(success)
		return true
	} catch (error) {
		toast(error instanceof Error ? error.message : String(error))
		return false
	}
}
