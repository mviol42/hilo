import { useEffect, useRef, useState } from 'react'
import type { Card as CardType } from '@/types'
import { Card } from './Card'

interface PlayAnimationProps {
  cards: CardType[]
  playerName: string
  resultMessage?: string  // Result message (pile blown, picked up pile, etc)
  resultType?: 'success' | 'warning' | 'info'  // Color coding for result
  nextTurnMessage?: string  // Whose turn is next
  isPickup?: boolean  // Is this displaying a pickup (where there are no cards)
  onComplete: () => void
}

export function PlayAnimation({
  cards,
  playerName,
  resultMessage,
  resultType = 'success',
  nextTurnMessage,
  isPickup,
  onComplete
}: PlayAnimationProps) {
  // Re-renders of the page (other players' moves, presence changes) must not
  // restart the timer, so the latest callback lives in a ref and the timer
  // runs once per mount. The page gives each action its own `key`.
  const onCompleteRef = useRef(onComplete)
  useEffect(() => {
    onCompleteRef.current = onComplete
  }, [onComplete])
  const hasExtra = !!(resultMessage || nextTurnMessage)
  const [duration] = useState(hasExtra ? 1200 : 650)
  useEffect(() => {
    const timer = setTimeout(() => onCompleteRef.current(), duration)
    return () => clearTimeout(timer)
  }, [duration])

  if (cards.length === 0 && !isPickup) return null

  const resultColorClass = {
    success: 'text-green-400',
    warning: 'text-orange-400',
    info: 'text-blue-400',
  }[resultType]

  return (
    <div className="fixed inset-0 flex flex-col items-center justify-center pointer-events-none z-50 bg-black/50">
      {!isPickup && (() => {
        return (
          <div className="flex flex-col items-center gap-4">
            <div className="text-2xl font-bold text-white mb-4">
              {playerName} played:
            </div>
            <div className="flex gap-2">
              {cards.map((card, index) => (
                <div key={`${card.rank}-${card.suit}-${index}`} className="animate-card-reveal">
                  <Card card={card} size="large" />
                </div>
              ))}
            </div>
        </div>
        )
      })()}
      
      {resultMessage && (
          <div className={`text-3xl font-bold mt-4 animate-card-reveal ${resultColorClass}`}>
            {resultMessage}
          </div>
        )}
        {nextTurnMessage && (
          <div className="text-xl text-gray-300 mt-2 animate-card-reveal">
            {nextTurnMessage}
          </div>
        )}
    </div>
  )
}
