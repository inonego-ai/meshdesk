//! meshdesk: the sections of one program. Each has its own folder and knows the core and what solves, not the others.

use meshdesk_core::args::{Section, run};

static SECTIONS: [Section; 4] =
    [meshdesk_desk::SECTION, meshdesk_knit::SECTION, meshdesk_mold::SECTION, meshdesk_comb::SECTION];

fn main() {
    run(&SECTIONS);
}
