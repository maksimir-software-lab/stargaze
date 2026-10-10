//! Credit lines for the deep-sky photographs, which their CC BY licenses require to be
//! shown with the images. Lines follow sprite layer order.

const SPRITE_CREDITS: &str = include_str!("../../../assets/textures/SPRITE_CREDITS");

/// The credit and license of the photograph in `sprite_layer`, such as
/// `ESO/G. Beccari (CC BY 4.0)`.
pub fn sprite_credit(sprite_layer: u32) -> Option<&'static str> {
    let line = SPRITE_CREDITS
        .lines()
        .nth(usize::try_from(sprite_layer).ok()?)?;
    let (_, credit_and_page) = line.split_once(": ")?;
    let (credit, _) = credit_and_page.rsplit_once(", http")?;

    Some(credit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_follow_sprite_layers() {
        assert_eq!(sprite_credit(0), Some("ESO/G. Beccari (CC BY 4.0)"));
        assert!(sprite_credit(1).is_some_and(|credit| credit.contains("T.A. Rector")));
        assert_eq!(sprite_credit(stargaze_astro::catalog::NO_SPRITE), None);
    }
}
