//! Reflection parity and angular-sign controls (N13-02, T-16).
use frob_lie::{
    AxisConvention, Frame, Isometry, IsometryError, JointSign, LieAlgebra, Mat3, Parity,
    Quat, Se3, So3, Transform, Twist, TwistIn, Vec3, Wrench, WrenchIn,
};
use fs_rand::StreamKey;
use std::io::{self, Write};

enum Link {}
impl Frame for Link {}
type Pose=Transform<Link,Link>;

fn v(x:f64,y:f64,z:f64)->Vec3{Vec3::new(x,y,z)}
fn basis()->[Vec3;3]{[v(1.,0.,0.),v(0.,1.,0.),v(0.,0.,1.)]}
fn sagittal()->Isometry{Isometry::mirror_through_plane(basis()[1],0.).unwrap()}

fn ulp(a:f64,b:f64,floor:f64)->f64{
    let scale=a.abs().max(b.abs()).max(floor);
    assert!(a.is_finite()&&b.is_finite()&&scale.is_finite());
    (a-b).abs()/(scale.next_up()-scale)
}
fn worst<const N:usize>(a:[f64;N],b:[f64;N],scale:f64)->f64{
    a.into_iter().zip(b).map(|(x,y)|ulp(x,y,scale)).fold(0.,f64::max)
}
fn xyz(u:Vec3)->[f64;3]{[u.x,u.y,u.z]}
fn matrix_law(s:Isometry,r:So3)->Mat3{
    // This oracle uses three polar maps only. Reusing the quaternion
    // helper here could propagate exactly the same sign defect twice.
    s.matrix().compose(r.matrix()).compose(s.matrix().transpose())
}

#[test]
fn sagittal_mirror_axes(){
    let [x,y,z]=basis();
    let s=sagittal();
    assert_eq!(s.parity(),Parity::Improper);
    assert_eq!(s.axial(y),y);
    assert_eq!(s.axial(x),x.scale(-1.));
    assert_eq!(s.axial(z),z.scale(-1.));
    assert_eq!(s.axial(y.scale(7.)),y.scale(7.));
    assert_eq!(s.twist(Twist::new(z,x)).angular.z,-1.);
    assert_eq!(s.polar(y),y.scale(-1.));
    let [pitch,roll,yaw]=[s.axial(y).y,s.axial(x).x,s.axial(z).z];
    writeln!(io::stdout().lock(),"sagittal pitch={pitch} roll={roll} yaw={yaw}").unwrap();
}

#[test]
fn coadjoint_spot_check(){
    let [x,y,z]=basis();
    let xi=Twist::new(x,y);
    let eta=Twist::new(y,z);
    let mu=Wrench::new(z,x);
    assert_eq!(xi.bracket(eta),Twist::new(z,y.scale(-1.)));
    assert_eq!(mu.pairing(xi.bracket(eta)),1.);
    assert_eq!(xi.coad(mu),Wrench::new(y+z,Vec3::default()));
    assert_eq!(xi.coad(mu).pairing(eta),1.);
}

#[test]
fn free_body_sign_check(){
    let omega=v(1.,1.,0.);
    let pi=v(1.,2.,0.);
    let zero=Vec3::default();
    let rate=Twist::new(omega,zero).coad(Wrench::new(pi,zero)).torque;
    assert_eq!(rate,v(0.,0.,-1.));
    assert_eq!(omega.dot(rate),0.);
    assert_eq!(omega.dot(rate.scale(-1.)),0.);
    assert_eq!(rate+omega.cross(pi),zero);
    assert_eq!(omega.cross(pi)-rate,v(0.,0.,2.));
}

#[test]
fn wrench_reflection_with_offset(){
    let [x,y,z]=basis();
    let s=Isometry::mirror_through_plane(y,0.5).unwrap();
    assert_eq!(s.point(y),Vec3::default());
    assert_eq!(s.wrench(Wrench::new(Vec3::default(),z)),Wrench::new(x,z));
    assert_eq!(s.twist(Twist::new(z,x)),Twist::new(z.scale(-1.),Vec3::default()));
}

#[test]
fn pairing_from_point_and_force(){
    let [x,y,z]=basis();
    let xi=Twist::new(z,x);
    for d in [0.,0.5,-2.] {
        let s=Isometry::mirror_through_plane(y,d).unwrap();
        let load=Wrench::new(x.cross(y),y);
        let force=s.polar(y);
        // Even an erroneous T mapping BOTH axial quantities as polar
        // preserves the bilinear pairing. Recover the moment independently.
        let load2=Wrench::new(s.point(x).cross(force),force);
        assert_eq!(load2.pairing(s.twist(xi)),load.pairing(xi));
        assert_eq!(load2,s.wrench(load));
    }
}

#[test]
fn parity_map_preserves_pairing_and_bracket(){
    let xi=Twist::new(v(1.,2.,3.),v(4.,-2.,1.));
    let eta=Twist::new(v(7.,-2.,0.),v(2.,3.,-1.));
    let w=Wrench::new(v(2.,-3.,1.),v(1.,7.,-6.));
    for (i,n) in basis().into_iter().chain([v(1.,2.,2.)]).enumerate(){
        let s=Isometry::mirror_through_plane(n,0.).unwrap();
        let limit=if i==3{64.}else{0.};
        let pair=ulp(s.wrench(w).pairing(s.twist(xi)),w.pairing(xi),1.);
        let a=s.twist(xi).bracket(s.twist(eta));
        let b=s.twist(xi.bracket(eta));
        assert!(pair<=limit,"pair {i} {pair}");
        assert!(worst(a.to_array(),b.to_array(),1.)<=limit,"bracket {i} {a:?} {b:?}");
    }
}

#[test]
fn mirrored_revolute_polar_form_negates(){
    let [x,_,z]=basis();
    let s=sagittal();
    let hinge=s.mirror_joint(z,AxisConvention::PolarRevolute);
    assert_eq!(hinge.axis,z);
    assert_eq!(hinge.sign,JointSign::Negate);
    assert_eq!(hinge.sign.fields_to_negate(),["coordinate","limits","encoder_sign","gear_sign"]);
    assert_eq!(hinge.sign.limits([-2.,5.]),[-5.,2.]);
    assert_eq!(hinge.sign.apply(-1.),1.);
    assert_eq!(hinge.sign.apply(24.),-24.);
    let slide=s.mirror_joint(x,AxisConvention::Prismatic);
    assert_eq!(slide.axis,s.polar(x));
    assert_eq!(slide.sign,JointSign::Keep);
    let screw=Twist::new(z,x+z.scale(0.25));
    let (image,keep)=s.mirror_screw(screw,AxisConvention::Axial);
    assert_eq!(keep,JointSign::Keep);
    assert_eq!(image.angular.dot(image.linear),-0.25);
    assert_eq!(s.mirror_screw(screw,AxisConvention::PolarRevolute),(image.scale(-1.),JointSign::Negate));
}

#[test]
fn proper_isometry_matches_typed_maps(){
    let mut poses=vec![Se3::identity(),Se3::exp(Twist::new(v(0.2,0.3,-0.4),v(0.4,1.1,-0.2))).unwrap()];
    for axis in basis(){
        let r=So3::try_from_quat(Quat::from_axis_angle(axis,std::f64::consts::PI)).unwrap();
        poses.push(Se3::from_parts(r,v(-7.,2.,6.)).unwrap());
    }
    let xi=Twist::new(v(1.,-2.,3.),v(-4.,1.,0.));
    let w=Wrench::new(xi.linear,xi.angular);
    for pose in poses{
        let g=Pose::new(pose);
        let s=Isometry::from_transform(g);
        let back:Pose=s.try_transform().unwrap();
        assert!(worst(back.raw().rotation().matrix().m,pose.rotation().matrix().m,1.)<=4.);
        assert!(worst(xyz(back.raw().translation()),xyz(pose.translation()),1.)<=4.);
        assert_eq!(s.twist(xi).to_array().map(f64::to_bits),
            g.twist_map().apply(TwistIn::new(xi)).raw().to_array().map(f64::to_bits));
        assert_eq!(s.wrench(w).to_array().map(f64::to_bits),
            g.wrench_pushforward().apply(WrenchIn::new(w)).raw().to_array().map(f64::to_bits));
    }
}

#[test]
fn improper_not_a_transform(){
    let s=sagittal();
    assert!(matches!(s.try_transform::<Link,Link>(),Err(IsometryError::Improper)));
    let t=Isometry::mirror_through_plane(basis()[0],0.5).unwrap();
    let proper=s.compose(t).unwrap();
    assert_eq!(proper.parity(),Parity::Proper);
    let p:Pose=proper.try_transform().unwrap();
    assert_eq!(p.raw().rotation().matrix(),proper.matrix());
    assert_eq!(s.inverse().unwrap(),s);
    let a=v(5.,-9.,-2.);
    assert_eq!(proper.point(a),s.point(t.point(a)));
    assert_eq!(proper.inverse().unwrap().point(proper.point(a)),a);
}

#[test]
fn signed_axes_checked_without_float_rounding(){
    let mut count=[0;2];
    for perm in [[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]]{
        for mask in 0..8{
            let mut rows=[[0i8;3];3];
            for (i,row) in rows.iter_mut().enumerate(){
                row[perm[i]]=if mask & (1<<i)==0{1}else{-1};
            }
            let s=Isometry::from_signed_axes(rows).unwrap();
            count[usize::from(s.parity()==Parity::Improper)]+=1;
            let [x,y,_]=basis();
            assert_eq!(s.polar(x).cross(s.polar(y)),s.axial(x.cross(y)));
            let input=[i64::MAX, -(1<<55)+3, -17];
            let expected=core::array::from_fn(|i|input[perm[i]]*i64::from(rows[i][perm[i]]));
            assert_eq!(s.polar_exact(input),Some(expected));
            assert_eq!(s.axial_exact(input),Some(expected.map(|q| q*i64::from(s.parity().sign()))));
        }
    }
    assert_eq!(count,[24,24]);
    let s=sagittal();
    assert_eq!(s.polar_exact([1,i64::MIN,3]),None);
    assert_eq!(s.axial_exact([1,i64::MIN,3]),Some([-1,i64::MIN,-3]));
    assert_eq!(s.axial_exact([i64::MIN,2,3]),None);
    let oblique=Isometry::mirror_through_plane(v(1.,2.,2.),0.).unwrap();
    assert_eq!(oblique.polar_exact([0;3]),None);
    assert_eq!(oblique.axial_exact([0;3]),None);
    for bad in [[[0;3];3],[[1,0,0],[1,0,0],[0,0,1]],[[1,1,0],[0,0,0],[0,0,1]],[[1,0,0],[0,-128,0],[0,0,1]]]{
        assert_eq!(Isometry::from_signed_axes(bad),Err(IsometryError::NotSignedAxes));
    }
}
