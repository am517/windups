
use super::*;
/// Responds with the first route whose key is a substring of the URL; records calls.
pub struct FakeHttp {
    pub routes: Vec<(&'static str, Value)>,
    pub calls: Mutex<Vec<String>>,
}
impl FakeHttp {
    pub fn new(routes: Vec<(&'static str, Value)>) -> Self {
        FakeHttp {
            routes,
            calls: Mutex::new(vec![]),
        }
    }
    fn hit(&self, url: &str) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.into());
        let v = self
            .routes
            .iter()
            .find(|(k, _)| url.contains(k))
            .map(|r| r.1.clone())
            .ok_or(format!("unrouted {url}"))?;
        // a route whose value is {"__status": N} answers with that HTTP error
        match v["__status"].as_u64() {
            Some(n) => Err(format!(
                "{}: HTTP {n} ",
                url.split('?').next().unwrap_or(url)
            )),
            None => Ok(v),
        }
    }
}
impl Http for FakeHttp {
    fn get(&self, url: &str, h: &[(&str, String)]) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("hdr {h:?}"));
        self.hit(url)
    }
    fn post(&self, url: &str, b: &Value) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("body {b}"));
        self.hit(url)
    }
}
