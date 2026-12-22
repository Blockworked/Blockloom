// Light arriving at the camera from one path that starts at a surface seen
// through the pixel, the surface's own glow left out.
fn trace_path(position: vec3<f32>, normal: vec3<f32>, wo: vec3<f32>, material: ResolvedMaterial, bounces: u32, rng: ptr<function, u32>) -> vec3<f32> {
    var radiance = vec3(0.0);
    var throughput = vec3(1.0);
    var origin = position + normal * RAY_T_MIN;
    var n = normal;
    var v = wo;
    var m = material;
    for (var bounce = 0u; bounce < bounces; bounce++) {
        let n_dot_v = max(dot(n, v), 0.0001);
        let f_ab = F_AB(m.perceptual_roughness, n_dot_v);

        // One light, weighted against the BRDF finding it.
        let mirror = m.roughness <= MIRROR_ROUGHNESS_THRESHOLD && m.metallic > 0.9999;
        if !mirror {
            let light = sample_random_light(origin, n, rng);
            var weight = 1.0;
            if light.brdf_rays_can_hit {
                let brdf_pdf_at_light = brdf_pdf(v, light.wi, n, m, f_ab);
                weight = power_heuristic(1.0 / light.inverse_solid_angle_pdf, brdf_pdf_at_light);
            }
            let brdf = evaluate_brdf(v, light.wi, n, m, f_ab);
            radiance += weight * throughput * light.radiance * light.inverse_pdf * brdf;
        }

        let next = evaluate_and_sample_brdf(v, n, m, f_ab, rng);
        if next.pdf == 0.0 { break; }
        throughput *= next.throughput;

        let ray = trace_ray(origin, next.wi, RAY_T_MIN, RAY_T_MAX, RAY_FLAG_NONE);
        if ray.kind == RAY_QUERY_INTERSECTION_NONE {
            radiance += throughput * sample_environment_map_light(next.wi);
            break;
        }
        let hit = resolve_ray_hit_full(ray);
        let hit_v = -next.wi;
        let facing = dot(hit.world_normal, hit_v);
        if facing > 0.0 && any(hit.material.emissive > vec3(0.0)) {
            let light_pdf = random_emissive_light_pdf(hit, ray.t, max(facing, 0.0001));
            radiance += power_heuristic(next.pdf, light_pdf) * throughput * hit.material.emissive;
        }

        origin = hit.world_position + hit.geometric_world_normal * RAY_T_MIN;
        n = hit.world_normal;
        v = hit_v;
        m = hit.material;

        // Russian roulette past the first bounce.
        if bounce > 0u {
            let survive = saturate(luminance(throughput));
            if rand_f(rng) >= survive { break; }
            throughput /= survive;
        }
    }
    return radiance;
}
