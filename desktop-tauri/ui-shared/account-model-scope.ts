type RoutableAccount = {
  enabled?: boolean
  hasCredentials?: boolean
  keyGroup?: { enabled?: boolean; models?: string[]; keyModels?: string[] }
}

export function accountCanRouteModel(account: RoutableAccount, model: string) {
  if (account.enabled === false || account.hasCredentials === false) return false
  const group = account.keyGroup
  if (group === undefined) return true
  const models = group && (Object.hasOwn(group, 'keyModels') ? group.keyModels : group.models)
  return group?.enabled === true && Array.isArray(models)
    && models.some(candidate => typeof candidate === 'string' && candidate.toLowerCase() === model.trim().toLowerCase())
}
