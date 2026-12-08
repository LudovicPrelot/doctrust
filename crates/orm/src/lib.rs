//! Miroir Rust de doctrine/orm (docs/compatibilite-php.md § K1.2).
//!
//! Chaque module calqué garde le chemin relatif, la casse et le nom de base de sa
//! source PHP et il est déclaré par `#[path]`. `#[allow(non_snake_case)]` est posé sur
//! le module calqué et s’hérite de tout son contenu : quand de vrais symboles y
//! seront portés, il sera ramené à eux (§ K1.2 point 2). Ce `lib.rs` est de
//! l’infrastructure de build.

#[allow(non_snake_case)]
#[path = "EntityManager.rs"]
pub mod EntityManager;

#[allow(non_snake_case)]
pub mod Internal {
    pub mod Hydration {
        // lib.rs est un fichier mod-rs : le chemin se résout dans src/Internal/Hydration/.
        #[path = "ObjectHydrator.rs"]
        pub mod ObjectHydrator;
    }
}
