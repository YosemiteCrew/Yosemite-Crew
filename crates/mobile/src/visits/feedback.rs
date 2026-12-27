use super::{Error, Host, Origin, Session, V, Visits, coalesce, json, truthy};

pub enum FeedbackMethod {
    Get,
    Post(V),
    Put(V),
}

pub trait FeedbackHost: Host {
    /// Bind the approved base origin and active session headers together.
    /// Send once, honoring cancellation, without redirects, retries or logging.
    /// Return the decoded response data, distinguishing absent data from JSON null.
    fn authenticated_feedback_once(
        &self,
        origin: Origin,
        path: &str,
        method: FeedbackMethod,
    ) -> Result<Option<V>, Error>;
}

fn normalize(value: &V) -> V {
    json!({
        "isRated": truthy(&value["isRated"]),
        "rating": value["rating"],
        "review": value["review"],
        "practitionerName": value["practitionerName"]
    })
}

impl<H: FeedbackHost> Visits<'_, H> {
    fn feedback(&self, route: &str, method: FeedbackMethod) -> Result<Option<V>, Error> {
        if self.session == Session::Absent {
            return Err(Error::SessionRequired);
        }
        self.host.authenticated_feedback_once(
            self.resolve_origin(self.origin),
            &format!("/v1/organisation-rating/{route}"),
            method,
        )
    }

    pub fn rate_organisation(
        &self,
        organisation_id: &str,
        rating: f64,
        review: &str,
    ) -> Result<Option<V>, Error> {
        let id = self.authenticated_segment(organisation_id)?;
        self.feedback(
            &id,
            FeedbackMethod::Post(json!({ "rating": rating, "review": review })),
        )
    }

    pub fn save_practitioner_feedback(
        &self,
        appointment_id: &str,
        rating: f64,
        review: &str,
    ) -> Result<Option<V>, Error> {
        let id = self.authenticated_segment(appointment_id)?;
        self.feedback(
            &format!("appointment/{id}/practitioner-feedback"),
            FeedbackMethod::Put(json!({ "rating": rating, "review": review })),
        )
    }

    pub fn get_organisation_rating_status(&self, organisation_id: &str) -> Result<V, Error> {
        let id = self.authenticated_segment(organisation_id)?;
        let data = self
            .feedback(&format!("{id}/is-rated"), FeedbackMethod::Get)?
            .unwrap_or_default();
        let payload = coalesce(&data["data"], &data);
        let rated = &payload["hasRated"];
        Ok(json!({
            "isRated": truthy(coalesce(rated, &payload["isRated"])),
            "rating": coalesce(&payload["rating"], &rated["rating"]),
            "review": coalesce(&payload["review"], &rated["review"])
        }))
    }

    fn practitioner_data(&self, route: &str, body: V) -> Result<V, Error> {
        self.feedback(route, FeedbackMethod::Post(body))?
            .filter(|data| !data.is_null())
            .ok_or(Error::Malformed)
    }

    pub fn get_practitioner_feedback(&self, appointment_id: &str) -> Result<V, Error> {
        let data = self.practitioner_data(
            "practitioner-feedback",
            json!({"appointmentId":appointment_id}),
        )?;
        Ok(normalize(&data["feedback"]))
    }

    pub fn get_practitioner_feedback_for_parent(&self) -> Result<V, Error> {
        let data = self.practitioner_data("practitioner-feedback/batch", json!({}))?;
        let mut result = json!({});
        // Object.entries also enumerates array indices and UTF-16 string indices.
        match &data["feedbackByAppointment"] {
            V::Object(entries) => {
                for (id, value) in entries {
                    result[id] = normalize(value);
                }
            }
            V::Array(values) => {
                for (index, value) in values.iter().enumerate() {
                    result[index.to_string()] = normalize(value);
                }
            }
            V::String(text) => {
                for (index, _) in text.encode_utf16().enumerate() {
                    result[index.to_string()] = normalize(&V::Null);
                }
            }
            _ => {}
        }
        Ok(result)
    }
}

pub mod state;
