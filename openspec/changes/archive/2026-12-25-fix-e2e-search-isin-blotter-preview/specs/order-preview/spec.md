# Spec Delta

## ADDED Requirements

### Requirement: Preview notional is formatted as money and commission is explicit

Preview `notional` SHALL be formatted with at least two fractional digits, preserving finer precision (`255` -> `255.00`, `10.5` -> `10.50`, `278.05` -> `278.05`). Preview responses SHALL include `currency`, `commission` and `commissionNote`; when the broker pre-check supplies no commission, `commission` SHALL be `null` and `commissionNote` SHALL state «Комиссия песочницы: не возвращается pre-check API» without inventing a number. The order ticket SHALL display the formatted notional with currency and a commission line.

#### Scenario: Whole-rouble notional

- **WHEN** preview computes a notional of 255
- **THEN** the response contains `"notional": "255.00"`
