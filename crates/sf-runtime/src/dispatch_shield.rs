use sf_protocol::Point;

pub trait DispatchShield: Send + Sync {
    fn raise(&self, action_points: &[Point]);
    fn lower(&self);
}

pub struct RaisedShield<'a>(&'a dyn DispatchShield);

impl<'a> RaisedShield<'a> {
    pub fn over(shield: &'a dyn DispatchShield, action_points: &[Point]) -> Self {
        shield.raise(action_points);
        Self(shield)
    }
}

impl Drop for RaisedShield<'_> {
    fn drop(&mut self) {
        self.0.lower();
    }
}
