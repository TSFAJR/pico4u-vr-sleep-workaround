import { invoke } from '@tauri-apps/api/core'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Toggle } from './ui/Toggle'

export function SteamVrAutoLaunch() {
  const { t } = useTranslation()
  const [enabled, setEnabled] = useState<boolean | null>(null)
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const pending = useRef(false)
  const mounted = useRef(false)

  async function refresh(value: boolean | null = null) {
    if (pending.current) return
    pending.current = true
    setBusy(true)
    setError(null)
    setSaved(false)
    try {
      const actual = await invoke<boolean>('steamvr_autolaunch', { enabled: value })
      if (mounted.current) {
        setEnabled(actual)
        setSaved(value !== null)
      }
    } catch (e) {
      if (mounted.current) {
        setEnabled(null) // A timeout can occur after SteamVR saved the setting.
        setError(typeof e === 'object' && e && 'detail' in e ? String(e.detail) : String(e))
      }
    } finally {
      pending.current = false
      if (mounted.current) setBusy(false)
    }
  }

  useEffect(() => {
    mounted.current = true
    void refresh()
    return () => {
      mounted.current = false
    }
  }, [])

  return (
    <div className='col-span-full text-sm text-[var(--app-text)]'>
      <Toggle
        checked={enabled === true}
        disabled={busy || enabled === null}
        onChange={(value) => void refresh(value)}
      >
        {t('ui_autolaunch')}
      </Toggle>
      <p className='mt-2 text-xs text-[var(--app-text-muted)]'>{t('ui_autolaunch_help')}</p>
      <p role='status' className='mt-1 text-xs text-[var(--app-text-muted)]'>
        {busy ? t('ui_autolaunch_busy') : saved ? t('ui_autolaunch_saved') : ''}
      </p>
      {error && (
        <div role='alert' className='mt-2 text-xs break-words'>
          <p>{t('ui_autolaunch_error')}</p>
          <details>
            <summary>{t('ui_autolaunch_details')}</summary>
            {error}
          </details>
          <button
            type='button'
            className='mt-1 underline'
            disabled={busy}
            onClick={() => void refresh()}
          >
            {t('ui_autolaunch_retry')}
          </button>
        </div>
      )}
    </div>
  )
}
