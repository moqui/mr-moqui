# count#Orders

Up: [OrderServices](../OrderServices.md) · [All artifacts](../../../README.md)

- **Service:** `shop.OrderServices.count#Orders`
- **Defined in:** `component://autodoc-shop/service/shop/OrderServices.xml` line 38 (autodoc-shop)
- **Type:** rust · **Location:** `shop::orders::count`
- **Authenticate:** true · **Transaction:** use-or-begin

## In parameters

None.

## Out parameters

| Parameter | Type | Required | Default | Description |
|---|---|---|---|---|
| `count` | `Long` |  |  |  |

## Used by and uses

```mermaid
flowchart LR
    center[["count#35;Orders"]]
```

### Used by

None.

### Uses

None.

## Definition

```xml
<service verb="count" noun="Orders" type="rust" location="shop::orders::count">
    <out-parameters>
        <parameter name="count" type="Long"/></out-parameters></service>
```
