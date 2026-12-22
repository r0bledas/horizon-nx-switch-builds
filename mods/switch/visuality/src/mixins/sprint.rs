fn sprint(
    runner: (Vec3, Vec3, Option<[i32; 3]>, f64, Option<usize>),
) -> (Vec3, Vec3, Option<[i32; 3]>, f64, Option<usize>) {
    let feet = runner.0;
    ::mod_visuality::bridge::sprint_particle([feet.x, feet.y, feet.z]);
    runner
}
