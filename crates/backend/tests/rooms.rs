use serde_json::{Value, json};
use yc_backend::rooms::*;
use yc_shared::rooms::Kind::{self, *};

struct Recorder<'a> {
    row: &'a Value,
    mode: &'a str,
    calls: Vec<Value>,
    owners: Vec<(Kind, String)>,
}
impl Storage for Recorder<'_> {
    fn validate_create(&self, org: &str, kind: Kind, payload: &Value) -> Result<(), Failure> {
        // These controller recordings supply service responses independently of field validity.
        assert!(matches!(kind, Unit | Group));
        assert_eq!(org, "a");
        assert_eq!(payload["organisationId"], org);
        if self.mode == "invalid" {
            return Err(Failure::Service(400, "Invalid input".into()));
        }
        Ok(())
    }

    fn owner(&mut self, org: &str, k: Kind, id: &str) -> Result<Option<String>, Failure> {
        assert_eq!(org, "a");
        self.owners.push((k, id.into()));
        Ok(match self.mode {
            "foreign" => Some("b".into()),
            "missing" => None,
            _ => Some("a".into()),
        })
    }
    fn execute(&mut self, org: &str, k: Kind, op: Operation<'_>) -> Result<Records, Failure> {
        assert_eq!(org, "a");
        let list = matches!(op, Operation::Rooms { .. } | Operation::Units { .. });
        self.calls.push(match op{
 Operation::Create(x)=>json!(["create",x]),
 Operation::Update(id,x) if k==Room=>json!(["update",id,x]),
 Operation::Update(id,x)=>json!(["update",id,org,x]),
 Operation::Delete(id)=>json!(["delete",id,org]),
 Operation::Get(id)=>json!(["getById",id,org]),
 Operation::Toggle(id)=>json!(["toggleAvailability",id,org]),
 Operation::Rooms{vacant_only:Some(v)}=>json!(["getSummaryByOrganizationId",org,{"vacantOnly":v}]),
 Operation::Rooms{vacant_only:None}=>json!(["getSummaryByOrganizationId",org]),
 Operation::Units{room,group,active}=>{
 let mut filters=json!({"organisationId":org,"roomId":room,"unitGroupId":group,"isActive":active});
 filters.as_object_mut().unwrap().retain(|_,x|!x.is_null());
 json!(["list",filters])
 }
 });
        match self.mode {
            "typed" => Err(Failure::Service(409, "Conflict".into())),
            "error" => Err(Failure::Unexpected),
            "shape" => Ok(Records::Many(vec![])),
            _ if list => {
                let mut second = self.row.clone();
                second["id"] = json!("j");
                Ok(Records::Many(vec![self.row.clone(), second]))
            }
            _ => Ok(Records::One(self.row.clone())),
        }
    }
}
fn practice() -> Practice<'static> {
    Practice {
        organisation: "a",
        active: true,
        view: true,
        edit: true,
    }
}
#[test]
fn controller_captures() {
    // Pinned controller recordings. Table indexes deduplicate repeated requests, calls and responses.
    let data: Value = serde_json::from_str(include_str!("rooms/legacy.json")).unwrap();
    let checks = data["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 145);
    for c in checks {
        let index = |i: usize| c[i].as_u64().unwrap() as usize;
        let lookup = |i| &data["table"][index(i)];
        let route = index(0);
        let (k, _, verb, path) = ROUTES[route];
        let meta = &data["routes"][route];
        let n = meta[0].as_u64().unwrap() as usize;
        assert_eq!(k, [Room, Unit, Group][n]);
        assert_eq!(verb, meta[1]);
        assert_eq!(path, meta[2]);
        let t = lookup(1);
        let mut store = Recorder {
            mode: t["mode"].as_str().unwrap_or(""),
            row: &data["rows"][n],
            calls: vec![],
            owners: vec![],
        };
        let default = json!({"resourceType":"Location"});
        let req = Request {
            id: t["id"].as_str().unwrap_or("i"),
            organisation: t["org"].as_str().unwrap_or("a"),
            query: &t["query"],
            body: t.get("body").unwrap_or(&default),
        };
        let (status, response) = handle(&mut store, Some(&practice()), route, req);
        assert_eq!(json!(store.calls), *lookup(2), "{c}");
        assert_eq!(json!(status), c[3], "{c}");
        assert_eq!(response, *lookup(4), "{c}");
    }
}
#[test]
fn practice_and_ownership_are_required() {
    let body = json!({"resourceType":"Location","partOf":{"reference":"Location/r"}});
    let request = || Request {
        id: "i",
        organisation: "a",
        query: &Value::Null,
        body: &body,
    };
    let mut store = Recorder {
        mode: "foreign",
        calls: vec![],
        owners: vec![],
        row: &json!({"organisationId":"b"}),
    };
    for (i, (_, _, verb, _)) in ROUTES.iter().enumerate() {
        assert_eq!(handle(&mut store, None, i, request()).0, 401);
        for p in [
            Practice {
                active: false,
                ..practice()
            },
            Practice {
                organisation: " ",
                ..practice()
            },
            Practice {
                view: *verb != "GET",
                edit: *verb == "GET",
                ..practice()
            },
        ] {
            assert_eq!(handle(&mut store, Some(&p), i, request()).0, 403);
        }
    }
    assert!(store.owners.is_empty());
    let p = practice();
    store.mode = "invalid";
    for route in [7, 11] {
        assert_eq!(
            handle(&mut store, Some(&p), route, request()),
            (400, json!({"message":"Invalid input"}))
        );
    }
    assert!(store.owners.is_empty());
    assert!(store.calls.is_empty());
    store.mode = "foreign";
    assert_eq!(handle(&mut store, Some(&p), 15, request()).0, 404);
    assert_eq!(
        handle(
            &mut store,
            Some(&p),
            2,
            Request {
                organisation: "b",
                ..request()
            }
        )
        .0,
        403
    );
    for i in [3, 5, 6, 7, 8, 10, 11, 12, 14] {
        assert_eq!(handle(&mut store, Some(&p), i, request()).0, 403)
    }
    assert!(store.owners.contains(&(Room, "r".into())));
    store.mode = "missing";
    assert_eq!(handle(&mut store, Some(&p), 1, request()).0, 403);
    assert!(store.calls.is_empty());
    store.mode = "";
    for i in [0, 2] {
        assert_eq!(handle(&mut store, Some(&p), i, request()).0, 500)
    }
    store.mode = "shape";
    assert_eq!(handle(&mut store, Some(&p), 0, request()).0, 500);
}
