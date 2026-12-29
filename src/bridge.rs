//! A stateless JNI boundary. Native data is dropped before the call returns.
use crate::{scan, Options};
use jni::{
    objects::{JObject, JObjectArray, JString},
    sys::{jint, jobjectArray},
    JNIEnv,
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
};

fn strings(env: &mut JNIEnv, array: JObjectArray) -> jni::errors::Result<Vec<String>> {
    let count = env.get_array_length(&array)?;
    let mut values = Vec::with_capacity(count as usize);
    for i in 0..count {
        let s = JString::from(env.get_object_array_element(&array, i)?);
        values.push(env.get_string(&s)?.into());
        env.delete_local_ref(s)?;
    }
    Ok(values)
}

fn java_rows(env: &mut JNIEnv, rows: Vec<Vec<String>>) -> jni::errors::Result<jobjectArray> {
    let result = env.new_object_array(rows.len() as i32, "[Ljava/lang/String;", JObject::null())?;
    let ty = env.find_class("java/lang/String")?;
    for (i, group) in rows.into_iter().enumerate() {
        let array = env.new_object_array(group.len() as i32, &ty, JObject::null())?;
        for (j, v) in group.into_iter().enumerate() {
            let text = env.new_string(v)?;
            env.set_object_array_element(&array, j as i32, &text)?;
            env.delete_local_ref(text)?;
        }
        env.set_object_array_element(&result, i as i32, &array)?;
        env.delete_local_ref(array)?;
    }
    Ok(result.into_raw())
}

#[no_mangle]
pub extern "system" fn Java_io_github_aspshijiu_dexsql_Native_scan(
    mut env: JNIEnv,
    _receiver: JObject,
    paths: JObjectArray,
    queries: JObjectArray,
    threads: jint,
    max_dex_mib: jint,
    max_hits: jint,
) -> jobjectArray {
    let result = catch_unwind(AssertUnwindSafe(|| -> crate::Result<jobjectArray> {
        if !(1..=1024).contains(&max_dex_mib) || max_hits <= 0 {
            return Err("invalid budget".into());
        }
        let opt = Options {
            threads: threads as usize,
            max_dex_bytes: (max_dex_mib as usize) << 20,
            max_hits: max_hits as usize,
        };
        let paths = strings(&mut env, paths)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        let queries = strings(&mut env, queries).map_err(|e| e.to_string())?;
        let rows = scan(
            &paths,
            &queries.iter().map(String::as_str).collect::<Vec<_>>(),
            opt,
        )?;
        java_rows(&mut env, rows).map_err(|e| e.to_string())
    }));
    let (exception, message) = match result {
        Ok(Ok(output)) => return output,
        Ok(Err(e)) => ("java/lang/IllegalArgumentException", e),
        Err(_) => (
            "java/lang/IllegalStateException",
            "native query failed".to_string(),
        ),
    };
    if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new(exception, message);
    }
    std::ptr::null_mut()
}
