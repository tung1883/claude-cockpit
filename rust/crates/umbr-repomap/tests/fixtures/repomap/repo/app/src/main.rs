mod web;
use shop_core::cart::Cart;

fn main() {
    web::serve(None::<Cart>);
}
