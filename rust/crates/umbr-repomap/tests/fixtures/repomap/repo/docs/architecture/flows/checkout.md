# Checkout

```mermaid
stateDiagram-v2
    [*] --> open
    %% code: core/src/cart.rs#Cart::add
    open --> open : add
    open --> paid : pay
    paid --> [*]
```

<!-- umbr:model model.qnt main=checkout invariant=safe -->
