import { brandIcon } from '../theme.ts'

export function BrandMark({ size = 28, className }: { size?: number; className?: string }) {
  return <img src={brandIcon()} width={size} height={size} alt="" draggable={false} className={className} />
}
