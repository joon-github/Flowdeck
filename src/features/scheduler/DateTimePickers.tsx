import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useState } from 'react'
import { formatDateLabel, monthGrid, shiftDate, weekdayLabels, weekdayOf } from './model'

interface DateProps {
  value: string
  today: string
  min?: string
  onChange: (date: string) => void
}

export function DatePicker({ value, today, min, onChange }: DateProps) {
  const [cursor, setCursor] = useState(() => {
    const [year, month] = value.split('-').map(Number)
    return { year, month: month - 1 }
  })
  const nextMonday = shiftDate(today, ((8 - weekdayOf(today)) % 7) || 7)
  const quick = [
    { label: '오늘', date: today },
    { label: '내일', date: shiftDate(today, 1) },
    { label: '다음 주 월요일', date: nextMonday },
  ]
  const move = (delta: number) => setCursor(({ year, month }) => {
    const next = month + delta
    return { year: year + Math.floor(next / 12), month: ((next % 12) + 12) % 12 }
  })
  const pick = (date: string) => {
    const [year, month] = date.split('-').map(Number)
    setCursor({ year, month: month - 1 })
    onChange(date)
  }

  return (
    <div className="schedule-date">
      <div className="schedule-chips" role="group" aria-label="빠른 날짜 선택">
        {quick.map((entry) => (
          <button key={entry.label} type="button" aria-pressed={value === entry.date} onClick={() => pick(entry.date)}>{entry.label}</button>
        ))}
      </div>
      <div className="schedule-calendar" role="group" aria-label="달력">
        <div className="schedule-calendar-head">
          <button type="button" aria-label="이전 달" onClick={() => move(-1)}><ChevronLeft size={14} aria-hidden="true" /></button>
          <strong>{cursor.year}년 {cursor.month + 1}월</strong>
          <button type="button" aria-label="다음 달" onClick={() => move(1)}><ChevronRight size={14} aria-hidden="true" /></button>
        </div>
        <div className="schedule-calendar-grid">
          {weekdayLabels.map((name) => <span key={name} className="schedule-calendar-weekday" aria-hidden="true">{name}</span>)}
          {monthGrid(cursor.year, cursor.month).map((date, index) => date ? (
            <button key={date} type="button" aria-label={formatDateLabel(date)} aria-pressed={date === value}
              data-today={date === today || undefined} disabled={Boolean(min && date < min)} onClick={() => onChange(date)}>
              {Number(date.slice(8))}
            </button>
          ) : <span key={`blank-${index}`} />)}
        </div>
      </div>
    </div>
  )
}

interface TimeProps {
  value: string
  onChange: (time: string) => void
}

const presets = ['09:00', '12:00', '18:00', '21:00']
const hours = Array.from({ length: 24 }, (_, hour) => String(hour).padStart(2, '0'))
const minuteSteps = Array.from({ length: 12 }, (_, step) => String(step * 5).padStart(2, '0'))

export function TimePicker({ value, onChange }: TimeProps) {
  const [hour, minute] = value.split(':')
  const minutes = minuteSteps.includes(minute) ? minuteSteps : [...minuteSteps, minute].sort()
  return (
    <div className="schedule-time">
      <div className="schedule-chips" role="group" aria-label="빠른 시간 선택">
        {presets.map((preset) => (
          <button key={preset} type="button" aria-pressed={value === preset} onClick={() => onChange(preset)}>{preset}</button>
        ))}
      </div>
      <div className="schedule-time-selects">
        <select aria-label="시" value={hour} onChange={(event) => onChange(`${event.target.value}:${minute}`)}>
          {hours.map((entry) => <option key={entry} value={entry}>{entry}시</option>)}
        </select>
        <span aria-hidden="true">:</span>
        <select aria-label="분" value={minute} onChange={(event) => onChange(`${hour}:${event.target.value}`)}>
          {minutes.map((entry) => <option key={entry} value={entry}>{entry}분</option>)}
        </select>
      </div>
    </div>
  )
}
