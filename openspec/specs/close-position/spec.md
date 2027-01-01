# close-position Specification

## Purpose

Кнопка «Закрыть позицию» в виджете `W-portfolio`: формирует встречную заявку на полное или выбранное количество лотов строго через штатный поток `preview → confirm → place` у того же брокера, где открыта позиция.

## Requirements

### Requirement: Close position uses normal preview-confirm-place flow at the holding broker

Кнопка «Закрыть» в `W-portfolio` SHALL открывать панель закрытия позиции с привязкой к `accountKey` брокера, удерживающего позицию, без кросс-брокерского закрытия. По умолчанию SHALL выбираться лимитная заявка по котировке исполняющего брокера с настраиваемым смещением в шагах цены; рыночная заявка SHALL быть доступна только для Алора, а для остальных брокеров отклоняться с `InvalidArgument`.

#### Scenario: Safety gates remain enforced on close position

- **WHEN** live выключен, либо счёт Финама не входит в разрешённый демо-счёт, либо `previewAccountKey` указывает на другого брокера
- **THEN** `POST /api/place` отклоняет заявку (`LiveDisabled` / `AccountMismatch`), а кнопка «Выставить» остаётся недоступной до успешного `preview` при включённом live
