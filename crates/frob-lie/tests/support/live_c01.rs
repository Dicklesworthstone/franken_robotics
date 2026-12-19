//! Bind the original C-01 law contract to the exact classifier. The small
//! reference arithmetic remains independent for checking its output.
use super::c01::{self, Certificate, Class, Classifier, Defect, InvalidSpan, Q, Reference, Screw};
use frob_core::exact::{Budget, Int, Rational};
use frob_lie::subgroups::{ClassifyError, HerveClass, ScrewBasis, classify};

pub struct Production(pub Defect);

fn fixture(q: &Rational) -> Q {
    let n = q
        .numerator()
        .to_string()
        .parse()
        .expect("fixture numerator");
    let d = q
        .denominator()
        .to_string()
        .parse()
        .expect("fixture denominator");
    c01::q(n, d)
}

fn exact(Q(n, d): Q) -> Rational {
    Rational::new(Int::from_i128(n), Int::from_i128(d), &mut Budget::default())
        .expect("exact fixture")
}

fn class(label: &HerveClass) -> Class {
    match label {
        HerveClass::Identity => Class::Identity,
        HerveClass::LineTranslation => Class::Line,
        HerveClass::Rotation => Class::Rotation,
        HerveClass::Helical { .. } => Class::Helix,
        HerveClass::PlanarTranslation => Class::Plane,
        HerveClass::Cylindrical => Class::Cylinder,
        HerveClass::SpatialTranslation => Class::Space,
        HerveClass::PlanarGliding => Class::Planar,
        HerveClass::Spherical => Class::Sphere,
        HerveClass::TranslatingScrew { .. } => Class::TranslatingScrew,
        HerveClass::Schoenflies => Class::Schonflies,
        HerveClass::Se3 => Class::Rigid,
    }
}

impl Classifier for Production {
    fn classify(&self, input: &[Screw]) -> Result<Certificate, InvalidSpan> {
        // KA-039 now drops the linear term in the production bracket.
        // The other legacy mutations retain their original plant sites.
        if !matches!(self.0, Defect::None | Defect::DropLinear) {
            return Reference(self.0).classify(input);
        }
        let rows = input.iter().map(|s| s.map(exact)).collect();
        let basis = ScrewBasis::new(rows);
        let result = match classify(&basis) {
            Err(ClassifyError::Degenerate { rank, dependent }) => {
                // C-01 asks for the span of a generating family after
                // appending a redundant multiple of its first row. That
                // family is an invalid list of independent coordinates.
                assert_eq!(rank + 1, input.len());
                assert_eq!(dependent, [rank]);
                classify(&ScrewBasis::new(basis.screws()[..rank].to_vec()))
            }
            result => result,
        }
        .expect("valid C-01 span");
        let group = result.generated_subgroup();
        let basis = group
            .reduced
            .screws()
            .iter()
            .map(|s| std::array::from_fn(|i| fixture(&s[i])))
            .collect::<Vec<_>>();
        let constants = group
            .reduced_constants()
            .expect("closed basis")
            .into_iter()
            .flatten()
            .map(|row| row.iter().map(fixture).collect())
            .collect();
        let angular_rank = group.angular_rows.len();
        Ok(Certificate {
            translations: basis.len() - angular_rank,
            angular_rank,
            class: class(&group.class),
            constants,
            basis,
            pitch: group.class.pitch().as_ref().map(fixture),
            product: (!result.closed_under_bracket()).then(|| input.to_vec()),
        })
    }
}
