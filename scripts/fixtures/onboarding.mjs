// Feature tests start after the desktop setup wizard and tour have been completed.
export async function completeFixtureOnboarding(context, base) {
  await context.addInitScript(origin => {
    if (location.origin !== origin || window !== top) return
    localStorage.setItem('workbuddy-onboarding-v1', JSON.stringify({ wizardDone: true, tourDone: true }))
  }, new URL(base).origin)
}
